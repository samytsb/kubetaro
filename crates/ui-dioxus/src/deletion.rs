//! What keeps an object that is being deleted, open in the detail, without drawing: what the
//! host said of it, the two actions of its "Pourquoi ?" and the commands it copies.
//!
//! The UI asks for nothing: when the object open in the detail is being deleted, the host
//! reads what keeps it ([`kd_api::deletion`]) and sends [`Event::DeletionUpdated`]. [`apply`]
//! keeps the last one. The Why tab draws it ([`crate::why_chain::deletion_chain`]); under it
//! [`crate::ui::why_deletion`] draws each finalizer and the way to force a Pod.

use kd_api::deletion::{Deletion, DeletionState, FinalizerHop, KnownFinalizer};
use kd_api::protected::ProtectedAction;
use kd_api::text::shell_word;
use kd_api::{Command, Event, ObjectKey};

use crate::state::UiState;

/// What the host said of an object that is being deleted.
#[derive(Debug, Clone, PartialEq)]
pub struct DeletionData {
    /// The object.
    pub object: ObjectKey,
    /// Where the reading stands.
    pub state: DeletionState,
}

/// Keeps what keeps the object of `event` ([`Event::DeletionUpdated`]).
pub fn apply(data: &mut Option<DeletionData>, event: Event) {
    if let Event::DeletionUpdated { object, state } = event {
        *data = Some(DeletionData { object, state });
    }
}

/// What the host said of `object`, if anything.
pub fn said<'d>(data: &'d Option<DeletionData>, object: &ObjectKey) -> Option<&'d DeletionState> {
    data.as_ref()
        .filter(|data| data.object == *object)
        .map(|data| &data.state)
}

/// Where what keeps `object` stands: being read until the host says more.
pub fn state_of<'d>(data: &'d Option<DeletionData>, object: &ObjectKey) -> &'d DeletionState {
    said(data, object).unwrap_or(&DeletionState::Reading)
}

/// What keeps `object`, once read.
pub fn read_of<'d>(data: &'d Option<DeletionData>, object: &ObjectKey) -> Option<&'d Deletion> {
    match said(data, object)? {
        DeletionState::Read { deletion } => Some(deletion),
        _ => None,
    }
}

/// Whether something broken keeps `object`: the red dot of its Why tab.
pub fn fails(data: &Option<DeletionData>, object: &ObjectKey) -> bool {
    read_of(data, object).is_some_and(Deletion::fails)
}

/// "Retirer ce finalizer…" clicked, or "Forcer la suppression…": the command to send. `None`
/// while the click guard of the detail runs ([`UiState::detail_click_guarded`]).
pub fn request_click(ui: &UiState, action: &ProtectedAction) -> Option<Command> {
    (!ui.detail_click_guarded()).then(|| Command::RequestProtectedAction {
        action: action.clone(),
    })
}

/// The command that takes `hop` away from the object of `deletion`. It names the finalizer and
/// its place: `kubectl` refuses it when the list changed in between. `None` when a part of it
/// cannot be written on a command line, and for the finalizer a Namespace keeps in its spec.
pub fn remove_command(
    deletion: &Deletion,
    hop: &FinalizerHop,
    context: Option<&str>,
) -> Option<String> {
    let place = (deletion.finalizers.iter())
        .filter(|other| other.known != Some(KnownFinalizer::NamespaceContent))
        .position(|other| other == hop)?;
    // The names Kubernetes takes have none of these: no text is escaped into the JSON.
    if hop.name.contains(['"', '\\']) {
        return None;
    }
    let path = format!("\"path\":\"/metadata/finalizers/{place}\"");
    let name = &hop.name;
    let patch =
        format!("[{{\"op\":\"test\",{path},\"value\":\"{name}\"}},{{\"op\":\"remove\",{path}}}]");
    let mut words = vec!["kubectl".to_string(), "patch".to_string()];
    words.push(shell_word(&deletion.resource)?);
    words.extend(target(&deletion.object, context)?);
    words.push("--type=json".to_string());
    words.push("-p".to_string());
    words.push(shell_word(&patch)?);
    Some(words.join(" "))
}

/// The command that deletes the Pod `pod` at once. `None` when a part of it cannot be written
/// on a command line.
pub fn force_command(pod: &ObjectKey, context: Option<&str>) -> Option<String> {
    let mut words = vec![
        "kubectl".to_string(),
        "delete".to_string(),
        "pod".to_string(),
    ];
    words.extend(target(pod, context)?);
    words.push("--grace-period=0".to_string());
    words.push("--force".to_string());
    Some(words.join(" "))
}

/// The name of `object`, its namespace and its context, as `kubectl` takes them. `None`
/// without a context: the command would go to the one the terminal uses.
fn target(object: &ObjectKey, context: Option<&str>) -> Option<Vec<String>> {
    let mut words = vec![shell_word(&object.name).filter(|name| !name.starts_with('-'))?];
    if let Some(namespace) = &object.namespace {
        words.push("-n".to_string());
        words.push(shell_word(namespace)?);
    }
    words.push("--context".to_string());
    words.push(shell_word(context?)?);
    Some(words)
}

#[cfg(test)]
mod tests {
    use kd_api::Kind;

    use super::*;
    use crate::fixture::deletion as fixture;

    #[test]
    fn what_keeps_another_object_is_never_shown() {
        let claim = fixture::claim_held();
        let other = ObjectKey::namespaced(claim.object.kind, "payments", "other");
        let mut data = None;
        assert_eq!(state_of(&data, &claim.object), &DeletionState::Reading);
        let (object, state) = (claim.object.clone(), fixture::read(claim));
        apply(
            &mut data,
            Event::DeletionUpdated {
                object: object.clone(),
                state,
            },
        );
        assert!(read_of(&data, &object).is_some());
        assert!(!fails(&data, &object), "a Pod that uses it is not a fault");
        assert_eq!(state_of(&data, &other), &DeletionState::Reading);
        assert_eq!(said(&data, &other), None);
    }

    #[test]
    fn the_copied_commands_name_one_object_and_one_context() {
        let claim = fixture::claim_held();
        assert_eq!(
            remove_command(&claim, &claim.finalizers[0], Some("kind-kwok-bench")).as_deref(),
            Some(
                "kubectl patch persistentvolumeclaims data-postgres-0 -n payments --context \
                 kind-kwok-bench --type=json -p '[{\"op\":\"test\",\"path\":\
                 \"/metadata/finalizers/0\",\"value\":\"kubernetes.io/pvc-protection\"},\
                 {\"op\":\"remove\",\"path\":\"/metadata/finalizers/0\"}]'"
            )
        );
        assert_eq!(
            remove_command(&claim, &claim.finalizers[0], None),
            None,
            "never the context of the terminal"
        );
        // The second finalizer of an Application is at its own place.
        let application = fixture::application_held();
        let command = remove_command(&application, &application.finalizers[1], Some("prod"));
        assert!(
            command
                .expect("a command")
                .contains("/metadata/finalizers/1")
        );
        // The one a Namespace keeps in its spec is none of the metadata.
        let namespace = fixture::namespace_left();
        assert_eq!(
            remove_command(&namespace, &namespace.finalizers[0], Some("prod")),
            None
        );
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "postgres-0");
        assert_eq!(
            force_command(&pod, Some("my ctx")).as_deref(),
            Some(
                "kubectl delete pod postgres-0 -n payments --context 'my ctx' --grace-period=0 \
                 --force"
            )
        );
        // A name read as an option writes no command.
        let option = ObjectKey::namespaced(Kind::Pod, "payments", "-A");
        assert_eq!(force_command(&option, Some("prod")), None);
    }
}
