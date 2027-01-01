use kd_api::debug_shell::{DebugContainer, DebugEnd, NONROOT_USER};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::*;
use crate::live::TransportError;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

const POD: &str = "/api/v1/namespaces/payments/pods/api-0";
const ADD: &str = "/api/v1/namespaces/payments/pods/api-0/ephemeralcontainers";
const UID: &str = "6f1c2d3e-0000-4000-8000-000000000001";

fn place() -> PodPlace {
    PodPlace {
        namespace: String::from("payments"),
        pod: String::from("api-0"),
    }
}

fn order() -> DebugOrder {
    DebugOrder {
        place: place(),
        uid: String::from(UID),
        name: String::from("debugger-ab12c"),
        image: String::from("busybox:1.36"),
        target: Some(String::from("app")),
        restricted_user: None,
    }
}

/// The Pod, with the state of its container `app` and those of its debug containers.
fn pod(app: Value, debug: &[(&str, &str, Value)]) -> Value {
    json!({
        "metadata": {"name": "api-0", "namespace": "payments", "uid": UID},
        "spec": {
            "nodeName": "worker-1",
            "containers": [{"name": "app", "image": "gcr.io/distroless/static"}],
            "ephemeralContainers": debug
                .iter()
                .map(|(name, image, _)| json!({"name": name, "image": image}))
                .collect::<Vec<_>>(),
        },
        "status": {
            "phase": "Running",
            "containerStatuses": [{"name": "app", "state": app}],
            "ephemeralContainerStatuses": debug
                .iter()
                .map(|(name, _, state)| json!({"name": name, "state": state}))
                .collect::<Vec<_>>(),
        },
    })
}

fn runs() -> Value {
    json!({"running": {"startedAt": "2026-12-25T10:00:00Z"}})
}

fn ended(code: i32, reason: &str, message: &str) -> Value {
    json!({"terminated": {"exitCode": code, "reason": reason, "message": message}})
}

fn waits(reason: &str, message: &str) -> Value {
    json!({"waiting": {"reason": reason, "message": message}})
}

/// The Pod while the debug container of [`order`] is in `state`.
fn starting(state: Value) -> FakeResponse {
    answer(&pod(runs(), &[("debugger-ab12c", "busybox:1.36", state)]))
}

fn answer(body: &Value) -> FakeResponse {
    FakeResponse::json(200, &body.to_string())
}

fn patch() -> RouteMatch {
    RouteMatch::new(http::Method::PATCH, ADD)
}

fn status(code: u16, message: &str, details: Value) -> FakeResponse {
    let body = json!({
        "kind": "Status", "apiVersion": "v1", "status": "Failure",
        "code": code, "message": message, "details": details,
    });
    FakeResponse::json(code, &body.to_string())
}

async fn add_with(response: FakeResponse) -> Result<(), DebugEnd> {
    let server = FakeApiServer::new();
    server.on(patch(), response);
    add(&server, &order()).await
}

async fn wait_with(responses: Vec<FakeResponse>) -> (Result<(), DebugEnd>, usize) {
    let server = FakeApiServer::new();
    for response in responses {
        server.on(RouteMatch::get(POD), response);
    }
    let end = wait(&server, &order()).await;
    (end, server.requests_to(POD).len())
}

async fn read_with(response: FakeResponse) -> Result<DebugPod, DebugEnd> {
    let server = FakeApiServer::new();
    server.on(RouteMatch::get(POD), response);
    read(&server, &place(), "app").await
}

// ------------------------------------------------------------------ the read

#[tokio::test]
async fn the_read_says_what_the_popup_needs() {
    let debug = [
        ("debugger-old01", "alpine:3.20", ended(0, "Completed", "")),
        ("debugger-run02", "nicolaka/netshoot", runs()),
    ];
    let read = read_with(answer(&pod(runs(), &debug))).await;
    assert_eq!(
        read,
        Ok(DebugPod {
            uid: String::from(UID),
            joins: true,
            user: NONROOT_USER,
            running: vec![DebugContainer {
                name: String::from("debugger-run02"),
                image: String::from("nicolaka/netshoot"),
            }],
        })
    );
}

#[tokio::test]
async fn a_target_that_does_not_run_is_not_joined() {
    let crashed = pod(waits("CrashLoopBackOff", "back-off 40s"), &[]);
    let read = read_with(answer(&crashed)).await.expect("the Pod");
    assert!(!read.joins);
}

#[tokio::test]
async fn the_restricted_user_is_the_one_of_the_container_then_of_the_pod() {
    let mut body = pod(runs(), &[]);
    body["spec"]["securityContext"] = json!({"runAsUser": 2000});
    let user = |read: Result<DebugPod, DebugEnd>| read.expect("the Pod").user;
    assert_eq!(user(read_with(answer(&body)).await), 2000);
    body["spec"]["containers"][0]["securityContext"] = json!({"runAsUser": 1500});
    assert_eq!(user(read_with(answer(&body)).await), 1500);
    // Root is what the restricted rights refuse.
    body["spec"]["containers"][0]["securityContext"] = json!({"runAsUser": 0});
    assert_eq!(user(read_with(answer(&body)).await), NONROOT_USER);
}

#[tokio::test]
async fn a_pod_that_cannot_take_one_is_said_before_anything_is_sent() {
    let mut fixed = pod(runs(), &[]);
    fixed["metadata"]["annotations"] = json!({"kubernetes.io/config.mirror": "1f2e"});
    assert_eq!(read_with(answer(&fixed)).await, Err(DebugEnd::StaticPod));
    let mut over = pod(ended(0, "Completed", ""), &[]);
    over["status"]["phase"] = json!("Succeeded");
    assert_eq!(read_with(answer(&over)).await, Err(DebugEnd::PodEnded));
    let mut leaving = pod(runs(), &[]);
    leaving["metadata"]["deletionTimestamp"] = json!("2026-12-25T10:00:00Z");
    assert_eq!(read_with(answer(&leaving)).await, Err(DebugEnd::PodEnded));
    let gone = status(404, "pods \"api-0\" not found", json!({"name": "api-0"}));
    assert_eq!(read_with(gone).await, Err(DebugEnd::PodGone));
    let unreachable = FakeResponse::fail(TransportError::Unreachable {
        server: String::from("fake"),
        reason: String::from("refused"),
    });
    assert_eq!(read_with(unreachable).await, Err(DebugEnd::Unreachable));
}

#[tokio::test]
async fn an_account_that_may_not_read_the_pod_is_told_which_right_it_lacks() {
    let message = "pods \"api-0\" is forbidden: User \"jane\" cannot get resource \"pods\" in \
                   API group \"\" in the namespace \"payments\"";
    let refused = read_with(FakeResponse::kube_status(403, "Forbidden", message)).await;
    assert_eq!(
        refused,
        Err(DebugEnd::Forbidden {
            verb: String::from("get"),
            resource: String::from("pods"),
            message: String::from(message),
            command: None,
        })
    );
}

// ------------------------------------------------------------------ the write

#[tokio::test]
async fn one_patch_adds_the_container_and_nothing_else() {
    let server = FakeApiServer::new();
    server.on(patch(), answer(&pod(runs(), &[])));
    assert_eq!(add(&server, &order()).await, Ok(()));
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.path, ADD);
    let content_type = request.headers.get("content-type").expect("a media type");
    assert_eq!(content_type, "application/strategic-merge-patch+json");
    let sent: Value = serde_json::from_slice(&request.body).expect("JSON");
    assert_eq!(
        sent,
        json!({
            "metadata": {"uid": UID},
            "spec": {"ephemeralContainers": [{
                "name": "debugger-ab12c",
                "image": "busybox:1.36",
                "command": ["sh", "-c", keeper(SILENCE_SECONDS)],
                "stdin": true,
                "stdinOnce": true,
                "terminationMessagePolicy": "File",
                "targetContainerName": "app",
                "securityContext": {"capabilities": {"add": ["SYS_PTRACE"]}},
            }]},
        })
    );
}

#[test]
fn the_restricted_form_is_the_one_of_kubectl_with_a_user() {
    let sent = body(&DebugOrder {
        target: None,
        restricted_user: Some(1500),
        ..order()
    });
    let container = &sent["spec"]["ephemeralContainers"][0];
    assert_eq!(
        container["securityContext"],
        json!({
            "runAsNonRoot": true,
            "runAsUser": 1500,
            "allowPrivilegeEscalation": false,
            "capabilities": {"drop": ["ALL"]},
            "seccompProfile": {"type": "RuntimeDefault"},
        })
    );
    // Without a container to join, the field is not there: an empty one is refused.
    assert!(container.get("targetContainerName").is_none());
}

#[tokio::test]
async fn each_refusal_of_the_write_is_said_for_what_it_is() {
    let rbac = "pods \"api-0\" is forbidden: User \"jane\" cannot patch resource \
                \"pods/ephemeralcontainers\" in API group \"\" in the namespace \"payments\"";
    assert_eq!(
        add_with(status(403, rbac, json!({"name": "api-0"}))).await,
        Err(DebugEnd::Forbidden {
            verb: String::from("patch"),
            resource: String::from("pods/ephemeralcontainers"),
            message: String::from(rbac),
            command: None,
        })
    );
    for (code, policy) in [
        (
            403,
            "pods \"api-0\" is forbidden: violates PodSecurity \"restricted:latest\": \
             allowPrivilegeEscalation != false",
        ),
        (
            400,
            "admission webhook \"validate.kyverno.svc-fail\" denied the request: no debug",
        ),
        (
            403,
            "pods \"api-0\" is forbidden: unable to validate against any security context \
             constraint: []",
        ),
        (
            422,
            "pods \"api-0\" is forbidden: ValidatingAdmissionPolicy 'caps' with binding 'all' \
             denied request: no",
        ),
    ] {
        assert_eq!(
            add_with(status(code, policy, json!({"name": "api-0"}))).await,
            Err(DebugEnd::Policy {
                message: String::from(policy),
                restricted: false,
            })
        );
    }
    let quota = "pods \"api-0\" is forbidden: exceeded quota: small, requested: pods=1";
    assert_eq!(
        add_with(status(403, quota, json!({"name": "api-0"}))).await,
        Err(DebugEnd::Refused {
            message: String::from(quota)
        })
    );
    // The subresource is unknown: the 404 names no object.
    let old = status(
        404,
        "the server could not find the requested resource",
        json!({}),
    );
    assert_eq!(add_with(old).await, Err(DebugEnd::TooOld));
    let gone = status(404, "pods \"api-0\" not found", json!({"name": "api-0"}));
    assert_eq!(add_with(gone).await, Err(DebugEnd::PodGone));
    let fixed = status(
        422,
        "Pod \"api-0\" is invalid: static pods do not support ephemeral containers",
        json!({"name": "api-0"}),
    );
    assert_eq!(add_with(fixed).await, Err(DebugEnd::StaticPod));
    let replaced = status(
        422,
        "Pod \"api-0\" is invalid: metadata.uid: field is immutable",
        json!({"name": "api-0", "causes": [{"field": "metadata.uid", "message": "immutable"}]}),
    );
    assert_eq!(add_with(replaced).await, Err(DebugEnd::PodGone));
    let unknown = status(401, "Unauthorized", json!({}));
    assert_eq!(
        add_with(unknown).await,
        Err(DebugEnd::Refused {
            message: String::from("Unauthorized")
        })
    );
}

/// Only a 401 and a 403 are a refusal. What the cluster wrote is kept, a page of a proxy is not.
#[tokio::test]
async fn an_error_of_the_cluster_is_said_with_its_status() {
    let failed = |status, message: &str| DebugEnd::Failed {
        status: Some(status),
        message: String::from(message),
    };
    let invalid = "Pod \"api-0\" is invalid: spec.ephemeralContainers[0].image: Required value";
    for (answered, expected) in [
        (
            status(500, "etcd is unhappy", json!({})),
            failed(500, "etcd is unhappy"),
        ),
        (
            status(422, invalid, json!({"name": "api-0"})),
            failed(422, invalid),
        ),
        (
            FakeResponse::json(503, "no endpoints available"),
            failed(503, "no endpoints available"),
        ),
        (
            FakeResponse::json(502, "<html>Bad Gateway</html>"),
            failed(502, ""),
        ),
    ] {
        assert_eq!(add_with(answered).await, Err(expected));
    }
    // The popup and the wait read the Pod: the cluster answers, it is not out of reach.
    let unhappy = || status(500, "etcd is unhappy", json!({}));
    let expected = failed(500, "etcd is unhappy");
    assert_eq!(read_with(unhappy()).await, Err(expected.clone()));
    let (end, _) = wait_with(vec![unhappy(), starting(runs())]).await;
    assert_eq!(end, Ok(()));
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(POD), unhappy());
    assert_eq!(wait(&server, &order()).await, Err(expected));
    assert_eq!(server.requests_to(POD).len(), LOST_READS);
}

#[tokio::test]
async fn a_policy_that_refuses_the_restricted_form_too_says_so() {
    let server = FakeApiServer::new();
    let message = "pods \"api-0\" is forbidden: violates PodSecurity \"restricted:latest\"";
    server.on(patch(), status(403, message, json!({"name": "api-0"})));
    let order = DebugOrder {
        restricted_user: Some(1500),
        ..order()
    };
    assert_eq!(
        add(&server, &order).await,
        Err(DebugEnd::Policy {
            message: String::from(message),
            restricted: true,
        })
    );
}

#[tokio::test]
async fn a_container_added_to_another_pod_is_noticed() {
    let mut other = pod(runs(), &[]);
    other["metadata"]["uid"] = json!("6f1c2d3e-0000-4000-8000-000000000002");
    assert_eq!(add_with(answer(&other)).await, Err(DebugEnd::PodGone));
}

#[tokio::test(start_paused = true)]
async fn a_write_without_an_answer_may_have_been_applied() {
    assert_eq!(
        add_with(FakeResponse::hang()).await,
        Err(DebugEnd::NoAnswer)
    );
}

// ------------------------------------------------------------------ the wait

#[tokio::test(start_paused = true)]
async fn it_waits_until_the_container_runs() {
    let (end, reads) = wait_with(vec![
        answer(&pod(runs(), &[])),
        starting(waits("PodInitializing", "")),
        starting(waits("ContainerCreating", "")),
        starting(runs()),
    ])
    .await;
    assert_eq!((end, reads), (Ok(()), 4));
}

#[tokio::test(start_paused = true)]
async fn an_image_that_cannot_be_downloaded_ends_the_wait_at_once() {
    let message = "failed to pull image \"busybox:1.36\": dial tcp: i/o timeout";
    for reason in ["ErrImagePull", "ImagePullBackOff", "ErrImageNeverPull"] {
        let (end, reads) = wait_with(vec![starting(waits(reason, message))]).await;
        let expected = DebugEnd::Image {
            image: String::from("busybox:1.36"),
            message: String::from(message),
        };
        assert_eq!((end, reads), (Err(expected), 1), "{reason}");
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_node_says_shows_no_account_of_an_address() {
    let says = "Head \"https://bot:kd-witness@images.test/v2/busybox\": forbidden";
    let (end, _) = wait_with(vec![starting(waits("ErrImagePull", says))]).await;
    let expected = DebugEnd::Image {
        image: String::from("busybox:1.36"),
        message: String::from("Head \"https://images.test/v2/busybox\": forbidden"),
    };
    assert_eq!(end, Err(expected));
}

#[tokio::test(start_paused = true)]
async fn an_image_without_sh_is_not_a_container_that_stopped() {
    let message = "failed to create containerd task: exec: \"sh\": executable file not found in \
                   $PATH: unknown";
    for state in [
        ended(128, "StartError", message),
        waits("RunContainerError", message),
        waits("CreateContainerError", message),
        ended(127, "Error", ""),
    ] {
        let (end, _) = wait_with(vec![starting(state)]).await;
        let image = String::from("busybox:1.36");
        assert_eq!(end, Err(DebugEnd::NoShell { image }));
    }
    let (end, _) = wait_with(vec![starting(ended(0, "Completed", ""))]).await;
    assert_eq!(end, Err(DebugEnd::Stopped { code: 0 }));
}

#[tokio::test(start_paused = true)]
async fn a_container_the_node_cannot_start_says_why() {
    let message = "container has runAsNonRoot and image will run as root";
    let refused = starting(waits("CreateContainerConfigError", message));
    let (end, _) = wait_with(vec![refused]).await;
    assert_eq!(
        end,
        Err(DebugEnd::CannotStart {
            message: String::from(message)
        })
    );
}

#[tokio::test(start_paused = true)]
async fn a_pod_that_ends_or_is_replaced_meanwhile_ends_the_wait() {
    let mut over = pod(ended(1, "Error", ""), &[]);
    over["status"]["phase"] = json!("Failed");
    assert_eq!(
        wait_with(vec![answer(&over)]).await.0,
        Err(DebugEnd::PodEnded)
    );
    let mut other = pod(runs(), &[("debugger-ab12c", "busybox:1.36", runs())]);
    other["metadata"]["uid"] = json!("6f1c2d3e-0000-4000-8000-000000000002");
    assert_eq!(
        wait_with(vec![answer(&other)]).await.0,
        Err(DebugEnd::PodGone)
    );
    let gone = status(404, "pods \"api-0\" not found", json!({"name": "api-0"}));
    assert_eq!(wait_with(vec![gone]).await.0, Err(DebugEnd::PodGone));
}

#[tokio::test(start_paused = true)]
async fn it_gives_up_after_five_minutes_with_what_the_node_said_last() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(POD),
        starting(waits("ContainerCreating", "waiting for the volume")),
    );
    let started = Instant::now();
    let end = wait(&server, &order()).await;
    assert_eq!(
        end,
        Err(DebugEnd::Timeout {
            message: String::from("waiting for the volume")
        })
    );
    let waited = started.elapsed();
    assert!(waited >= START_LIMIT && waited < START_LIMIT + REQUEST_DEADLINE);
    // Once a second at first, then every two seconds: the API server is not hammered.
    assert!(server.requests_to(POD).len() < 170);
}

#[tokio::test(start_paused = true)]
async fn a_read_lost_on_the_way_is_not_the_end() {
    let lost = || {
        FakeResponse::fail(TransportError::Unreachable {
            server: String::from("fake"),
            reason: String::from("reset"),
        })
    };
    let (end, _) = wait_with(vec![lost(), lost(), starting(runs())]).await;
    assert_eq!(end, Ok(()));
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(POD), lost());
    assert_eq!(wait(&server, &order()).await, Err(DebugEnd::Unreachable));
    assert_eq!(server.requests_to(POD).len(), LOST_READS);
}

// ------------------------------------------------------------------ its name and its program

#[test]
fn a_name_is_the_one_kubectl_would_give() {
    let name = container_name().expect("a random source");
    let suffix = name.strip_prefix("debugger-").expect("the prefix");
    assert_eq!(suffix.len(), 5);
    assert!(
        suffix
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    );
    assert_ne!(Some(name), container_name());
}

/// The main program, in the shells of this computer.
#[cfg(unix)]
mod keeper {
    use std::io::Write;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use super::super::keeper;

    /// The longest a test waits for a shell to end.
    const DEADLINE: Duration = Duration::from_secs(10);

    fn shells() -> Vec<&'static str> {
        ["/bin/sh", "/bin/dash", "/bin/bash"]
            .into_iter()
            .filter(|path| std::path::Path::new(path).exists())
            .collect()
    }

    fn start(shell: &str, seconds: u32) -> Child {
        Command::new(shell)
            .args(["-c", &keeper(seconds)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("a shell")
    }

    /// How long `child` took to end. It is killed when it does not.
    fn end(mut child: Child, shell: &str) -> Duration {
        let started = Instant::now();
        loop {
            if child.try_wait().expect("its status").is_some() {
                return started.elapsed();
            }
            if started.elapsed() > DEADLINE {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{shell} still runs");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn it_ends_when_the_app_lets_go() {
        for shell in shells() {
            let mut child = start(shell, 60);
            let mut stdin = child.stdin.take().expect("its input");
            stdin.write_all(b"\n\n").expect("two signs");
            drop(stdin);
            assert!(end(child, shell) < DEADLINE, "{shell}");
        }
    }

    #[test]
    fn it_ends_without_a_sign_and_lives_on_with_them() {
        for shell in shells() {
            let mut child = start(shell, 2);
            let mut stdin = child.stdin.take().expect("its input");
            for _ in 0..8 {
                std::thread::sleep(Duration::from_millis(400));
                stdin.write_all(b"\n").expect("a sign");
                stdin.flush().expect("a sign");
                assert!(child.try_wait().expect("its status").is_none(), "{shell}");
            }
            // The input stays open: a connection that went silent, a computer that sleeps.
            let quiet = end(child, shell);
            assert!(quiet >= Duration::from_secs(1), "{shell}: {quiet:?}");
            drop(stdin);
        }
    }
}
