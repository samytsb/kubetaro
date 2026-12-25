//! The popup of a debug container (T8): what it waits for, and what its buttons do.

use kd_api::debug_shell::{DebugChoice, DebugContainer, DebugEnd, DebugPod, DebugRead};

use super::*;

const UID: &str = "6f1c2d3e-0000-4000-8000-000000000001";

/// The Pod, as read for the popup.
fn read_pod() -> DebugPod {
    DebugPod {
        uid: UID.to_string(),
        joins: true,
        user: 1500,
        running: vec![DebugContainer {
            name: "debugger-old01".to_string(),
            image: "alpine:3.20".to_string(),
        }],
    }
}

/// Asks for the popup of `shell`: the read it starts, and what it says at first.
fn asked(host: &mut ProtectedHost, shell: ExecShellChoice, gate: &Gate<'_>) -> (u64, u64) {
    let action = ProtectedAction::Exec {
        pod: pod(),
        container: "app".to_string(),
        shell,
        language: "en".to_string(),
    };
    let tasks = host.handle(&Command::RequestProtectedAction { action }, gate);
    let [
        ProtectedTask::ReadDebug {
            id,
            pod: read,
            container,
        },
    ] = tasks.as_slice()
    else {
        panic!("{tasks:?}");
    };
    assert_eq!((read, container.as_str()), (&pod(), "app"));
    let (request, facts) = popup(host);
    assert!(facts.in_app());
    let debug = facts.debug.expect("a debug container");
    assert_eq!(debug.pod, DebugRead::Waiting);
    assert_eq!(debug.restricted, shell == ExecShellChoice::DebugRestricted);
    (*id, request)
}

/// The popup just sent.
fn popup(host: &mut ProtectedHost) -> (u64, ExecFacts) {
    let events = sent(host);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    (request.request, request.exec.clone().expect("an exec"))
}

/// The popup of `shell` once `read` came.
fn ready(
    host: &mut ProtectedHost,
    shell: ExecShellChoice,
    read: DebugRead,
    gate: &Gate<'_>,
) -> u64 {
    let (id, before) = asked(host, shell, gate);
    host.apply(ProtectedInput::DebugRead {
        id,
        read: read.clone(),
    });
    let (request, facts) = popup(host);
    assert_ne!(request, before, "the popup changed: so did its number");
    assert_eq!(facts.debug.expect("a debug container").pod, read);
    request
}

fn add(request: u64, image: &str) -> Command {
    Command::OpenDebugShell {
        request,
        choice: DebugChoice::Add {
            image: image.to_string(),
        },
    }
}

/// What the host says of a button that opened nothing.
fn rejected(host: &mut ProtectedHost, command: &Command, gate: &Gate<'_>) -> Code {
    assert!(host.handle(command, gate).is_empty());
    match sent(host).as_slice() {
        [Event::ConfirmationRejected { code, .. } | Event::ActionUnavailable { code, .. }] => *code,
        events => panic!("{events:?}"),
    }
}

#[test]
fn the_button_adds_the_container_the_popup_said() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    for (shell, restricted) in [
        (ExecShellChoice::KubectlDebug, false),
        (ExecShellChoice::DebugRestricted, true),
    ] {
        let read = DebugRead::Ready(read_pod());
        let request = ready(&mut host, shell, read, &gate);
        let tasks = host.handle(&add(request, "alpine:3.20"), &gate);
        let [ProtectedTask::DebugShell { id, order }] = tasks.as_slice() else {
            panic!("{tasks:?}");
        };
        assert_eq!(
            **order,
            DebugTask {
                pod: pod(),
                target: "app".to_string(),
                facts: read_pod(),
                restricted,
                choice: DebugChoice::Add {
                    image: "alpine:3.20".to_string()
                },
            }
        );
        host.apply(ProtectedInput::Shell { id: *id });
        assert_eq!(sent(&mut host), vec![Event::ShellOpened { pod: pod() }]);
        // Once.
        assert_eq!(
            rejected(&mut host, &add(request, "alpine:3.20"), &gate),
            Code::ProtectedRequestStale
        );
    }
}

#[test]
fn a_debug_container_that_runs_is_entered_and_no_other() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let enter = |request: u64, container: &str| Command::OpenDebugShell {
        request,
        choice: DebugChoice::Enter {
            container: container.to_string(),
        },
    };
    let read = || DebugRead::Ready(read_pod());
    let request = ready(&mut host, ExecShellChoice::KubectlDebug, read(), &gate);
    let tasks = host.handle(&enter(request, "debugger-old01"), &gate);
    assert!(matches!(
        tasks.as_slice(),
        [ProtectedTask::DebugShell { .. }]
    ));
    sent(&mut host);
    // `app` is the container aimed at: the popup never offered it.
    let request = ready(&mut host, ExecShellChoice::KubectlDebug, read(), &gate);
    assert_eq!(
        rejected(&mut host, &enter(request, "app"), &gate),
        Code::ProtectedRequestStale
    );
}

#[test]
fn nothing_is_added_before_the_pod_is_read_or_when_it_cannot_be() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let (read, request) = asked(&mut host, ExecShellChoice::KubectlDebug, &gate);
    assert_eq!(
        rejected(&mut host, &add(request, "alpine"), &gate),
        Code::ProtectedRequestStale
    );
    // The popup is still there, and its read still counts.
    host.apply(ProtectedInput::DebugRead {
        id: read,
        read: DebugRead::Refused(DebugEnd::StaticPod),
    });
    let (request, _) = popup(&mut host);
    assert_eq!(
        rejected(&mut host, &add(request, "alpine"), &gate),
        Code::ProtectedRequestStale
    );
    // Closed, or replaced: its answer opens nothing.
    let (read, _) = asked(&mut host, ExecShellChoice::KubectlDebug, &gate);
    host.handle(&Command::CancelProtectedAction, &gate);
    host.apply(ProtectedInput::DebugRead {
        id: read,
        read: DebugRead::Ready(read_pod()),
    });
    assert!(sent(&mut host).is_empty());
    assert!(host.pending().is_none());
}

#[test]
fn a_text_that_is_not_an_image_is_sent_nowhere() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    for text in ["", "busybox --privileged", "-busybox", "BusyBox"] {
        let read = DebugRead::Ready(read_pod());
        let request = ready(&mut host, ExecShellChoice::KubectlDebug, read, &gate);
        assert_eq!(
            rejected(&mut host, &add(request, text), &gate),
            Code::ExecInvalidArgument
        );
    }
}

#[test]
fn the_other_buttons_do_not_confirm_it_and_it_confirms_nothing_else() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let read = DebugRead::Ready(read_pod());
    let request = ready(&mut host, ExecShellChoice::KubectlDebug, read, &gate);
    for command in [
        Command::OpenShell { request },
        Command::ConfirmProtectedAction { request },
    ] {
        assert_eq!(
            rejected(&mut host, &command, &gate),
            Code::ProtectedRequestStale
        );
    }
    let (request, _) = exec_popup(&mut host, ExecShellChoice::Bash, &gate);
    assert_eq!(
        rejected(&mut host, &add(request, "alpine"), &gate),
        Code::ProtectedRequestStale
    );
}

#[test]
fn it_goes_stale_with_the_context_the_identity_and_the_connection() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let read = || DebugRead::Ready(read_pod());
    let request = ready(&mut host, ExecShellChoice::KubectlDebug, read(), &gate);
    let other = live(&identity, OTHER_CONTEXT);
    assert_eq!(
        rejected(&mut host, &add(request, "alpine"), &other),
        Code::ProtectedRequestStale
    );
    let request = ready(&mut host, ExecShellChoice::KubectlDebug, read(), &gate);
    let mut offline = live(&identity, CONTEXT);
    offline.connected = false;
    assert_eq!(
        rejected(&mut host, &add(request, "alpine"), &offline),
        Code::ProtectedOffline
    );
}
