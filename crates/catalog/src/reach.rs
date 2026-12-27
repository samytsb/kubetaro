//! The texts of the "Pourquoi ?" of a Service, of an Ingress and of an HTTPRoute: the way of
//! a request, the step where it stops, and what was checked when nothing is wrong. The words
//! shared with the other "Pourquoi ?" are in [`crate::why`]. Kubernetes words are never
//! translated.

/// The keys, each with its English text.
pub mod keys {
    /// "Following a request to its Pods…": the line while the way is read.
    pub const READING: &str = "reach.reading";
    /// "The way to {name}": the heading before the way is there.
    pub const WAITING: &str = "reach.waiting";
    /// "This object no longer exists": the Service or the Ingress was deleted.
    pub const GONE: &str = "reach.gone";
    /// "read at {time}": when the cluster was asked.
    pub const READ_AT: &str = "reach.read_at";
    /// "Checked: {list}. The app sent no request to the Service.": what was looked at, and
    /// that nothing was sent to the Service.
    pub const CHECKED: &str = "reach.checked";

    /// "{name}: nothing blocks on the way that was checked": nothing is wrong on the way.
    pub const FINE: &str = "reach.fine";
    /// "{name}: nothing blocks in what could be read": nothing is wrong in the steps that
    /// could be read.
    pub const FINE_PARTLY: &str = "reach.fine_partly";
    /// "The IngressClass {class} does not exist": the IngressClass does not exist.
    pub const CLASS_MISSING: &str = "reach.class_missing";
    /// "{name} names no class, and the cluster has no default one: controllers may ignore
    /// it": the Ingress has no class and the cluster has no default one (a lead).
    pub const NO_CLASS: &str = "reach.no_class";
    /// "{name} has no address: maybe no controller has taken it yet": the Ingress has no
    /// address (a lead).
    pub const NO_INGRESS_ADDRESS: &str = "reach.no_ingress_address";
    /// "The TLS Secret {secret} does not exist": a TLS Secret does not exist.
    pub const TLS_MISSING: &str = "reach.tls_missing";
    /// "The Service {service} does not exist": the backend Service does not exist.
    pub const SERVICE_MISSING: &str = "reach.service_missing";
    /// "The Service {service} has no port {port}": the Service has no such port.
    pub const PORT_MISSING: &str = "reach.port_missing";
    /// "{service} has no external address yet": a LoadBalancer without an external address.
    pub const NO_ADDRESS: &str = "reach.no_address";
    /// "The selector of {service} matches no Pod": the selector matches no Pod.
    pub const NO_POD: &str = "reach.no_pod";
    /// "{service} has no Pod: {workload} is scaled to 0": the workload behind the Service is
    /// at 0.
    pub const SCALED: &str = "reach.scaled";
    /// "{service} has no Pod: {workload} could not create any": the workload behind the
    /// Service has no Pod.
    pub const NOT_CREATED: &str = "reach.not_created";
    /// "No Pod of {service} is ready": no selected Pod is ready.
    pub const NOT_READY: &str = "reach.not_ready";
    /// "No Pod of {service} declares a port named {target}": no selected Pod declares the
    /// port name.
    pub const TARGET_UNKNOWN: &str = "reach.target_unknown";
    /// "The port {port} of {service} goes to {target}, which its Pods do not declare
    /// ({ports}). A container can listen without declaring it": no selected Pod declares the
    /// port number (a lead).
    pub const TARGET_UNDECLARED: &str = "reach.target_undeclared";
    /// "{service} has no ready address": no ready address in the EndpointSlices.
    pub const NO_ENDPOINT: &str = "reach.no_endpoint";
    /// "The Gateway {gateway} does not exist": the Gateway does not exist.
    pub const GATEWAY_MISSING: &str = "reach.gateway_missing";
    /// "The GatewayClass {class} does not exist": the GatewayClass does not exist.
    pub const GATEWAY_CLASS_MISSING: &str = "reach.gateway_class_missing";
    /// "The Gateway {gateway} is not ready": its controller says that the Gateway is not ready.
    pub const GATEWAY_NOT_READY: &str = "reach.gateway_not_ready";
    /// "The listener {listener} of the Gateway {gateway} is not ready": its controller says that
    /// a listener is not ready.
    pub const LISTENER_NOT_READY: &str = "reach.listener_not_ready";
    /// "The Gateway {gateway} does not accept {name}": the Gateway refuses the HTTPRoute.
    pub const ROUTE_NOT_ACCEPTED: &str = "reach.route_not_accepted";
    /// "No controller has answered for {name} on the Gateway {gateway} yet": the status of the
    /// HTTPRoute says nothing of the Gateway (a lead).
    pub const ROUTE_UNANSWERED: &str = "reach.route_unanswered";
    /// "{name} is attached to no Gateway": the HTTPRoute has no parent.
    pub const NO_GATEWAY: &str = "reach.no_gateway";
    /// "A backend of {name} cannot be used": `ResolvedRefs` is `False`, and nothing else says
    /// which backend.
    pub const BACKEND_REFUSED: &str = "reach.backend_refused";
    /// "Some rules of {name} are ignored": the controller ignores some rules.
    pub const RULES_LEFT_OUT: &str = "reach.rules_left_out";
    /// "Some rules of {name} have no backend": rules with neither a backend nor a redirect (a
    /// lead).
    pub const RULE_WITHOUT_BACKEND: &str = "reach.rule_without_backend";
    /// "The namespace {namespace} does not let {name} use the Service {service}": no
    /// ReferenceGrant lets the HTTPRoute use a Service of another namespace.
    pub const NOT_GRANTED: &str = "reach.not_granted";

    /// "No controller takes an Ingress of a class that does not exist".
    pub const CLASS_MISSING_WHY: &str = "reach.class_missing_why";
    /// "The Ingress names it for HTTPS: its certificate cannot be served".
    pub const TLS_MISSING_WHY: &str = "reach.tls_missing_why";
    /// "A rule sends to a Service that is not in the namespace {namespace}".
    pub const SERVICE_MISSING_WHY: &str = "reach.service_missing_why";
    /// "A rule asks for a port that is not one of the Service".
    pub const PORT_MISSING_WHY: &str = "reach.port_missing_why";
    /// "The cluster has not given this LoadBalancer an address".
    pub const NO_ADDRESS_WHY: &str = "reach.no_address_why";
    /// "{count} Pods run in the namespace, none of them has all these labels" (counted):
    /// counted: the Pods that run in the namespace.
    pub const NO_POD_WHY: &str = "reach.no_pod_why";
    /// "No Pod runs in the namespace {namespace}".
    pub const NAMESPACE_EMPTY: &str = "reach.namespace_empty";
    /// "{count} Pods have every other label, but {label}={found} instead of {wanted}: {pods}"
    /// (counted): counted: the Pods that match every label but one.
    pub const NEAR: &str = "reach.near";
    /// "{count} Pods have every other label, but no label {label}: {pods}" (counted):
    /// counted: the Pods that match every label but one they do not have.
    pub const NEAR_WITHOUT: &str = "reach.near_without";
    /// "{count} Pods have {label}={found}, which looks like {wanted}: {pods}" (counted):
    /// counted: the Pods whose only label asked for has a value that looks like it.
    pub const NEAR_ALIKE: &str = "reach.near_alike";
    /// "Its spec asks for it: with 0 replicas, no Pod can answer. It is not a failure".
    pub const SCALED_WHY: &str = "reach.scaled_why";
    /// "It asks for {count} Pods and has none: its Events say why" (counted): counted: the
    /// Pods it asks for.
    pub const NOT_CREATED_WHY: &str = "reach.not_created_why";
    /// "Not ready: the Service sends it no request".
    pub const NOT_READY_WHY: &str = "reach.not_ready_why";
    /// "The port {port} of the Service goes to that name. Its Pods declare: {ports}".
    pub const TARGET_UNKNOWN_WHY: &str = "reach.target_unknown_why";
    /// "The port {port} of the Service goes to that name. Its Pods declare no port".
    pub const TARGET_NONE_WHY: &str = "reach.target_none_why";
    /// "A Service sends its requests to the ready addresses written here, and there is none".
    pub const NO_ENDPOINT_WHY: &str = "reach.no_endpoint_why";
    /// "The route is attached to it: no request can come in there".
    pub const GATEWAY_MISSING_WHY: &str = "reach.gateway_missing_why";
    /// "No controller takes a Gateway of a class that does not exist".
    pub const GATEWAY_CLASS_MISSING_WHY: &str = "reach.gateway_class_missing_why";
    /// "The controller of the Gateway gives the reason: {reason}".
    pub const CONTROLLER_SAYS: &str = "reach.controller_says";
    /// "No listener of the Gateway lets this route in: their allowedRoutes filter the namespaces
    /// and the kinds of routes".
    pub const NOT_ALLOWED_WHY: &str = "reach.not_allowed_why";
    /// "The listeners of the Gateway take none of the host names of this route: {listeners}".
    pub const HOSTNAME_WHY: &str = "reach.hostname_why";
    /// "The route asks for the listener {asked}, which the Gateway does not have. Its listeners:
    /// {listeners}".
    pub const LISTENER_MISSING_WHY: &str = "reach.listener_missing_why";
    /// "The status of the route says nothing of this Gateway: its controller has not seen it
    /// yet, or is not running".
    pub const ROUTE_UNANSWERED_WHY: &str = "reach.route_unanswered_why";
    /// "Its parentRefs are empty: no request comes in through this route".
    pub const NO_GATEWAY_WHY: &str = "reach.no_gateway_why";
    /// "Neither backendRefs nor a redirect: a request goes nowhere from there".
    pub const RULE_WITHOUT_BACKEND_WHY: &str = "reach.rule_without_backend_why";
    /// "A route needs a ReferenceGrant in {namespace} to send to its Services, and none allows
    /// this one".
    pub const NOT_GRANTED_WHY: &str = "reach.not_granted_why";

    /// "Not found": the state of an object that does not exist.
    pub const MISSING: &str = "reach.missing";
    /// "No address": the state of an Ingress or a LoadBalancer without an address.
    pub const WITHOUT_ADDRESS: &str = "reach.without_address";
    /// "Ready": the state of a ready Pod.
    pub const READY: &str = "reach.ready";
    /// "{count}/{pods} Pods ready" (counted): the state of a Service: its ready Pods.
    pub const PODS_READY: &str = "reach.pods_ready";
    /// "{count} replicas" (counted): counted: the replicas a workload asks for.
    pub const REPLICAS: &str = "reach.replicas";
    /// "Selects {selector}": the selector of a Service.
    pub const SELECTS: &str = "reach.selects";
    /// "Ready addresses: {ready}. Not ready: {not_ready}": the addresses of the
    /// EndpointSlices.
    pub const ADDRESSES: &str = "reach.addresses";
    /// "Class {class}": the class of an Ingress.
    pub const CLASS: &str = "reach.class";
    /// "Class {class}, the default one": the default class of the cluster, for an Ingress
    /// that names none.
    pub const CLASS_DEFAULT: &str = "reach.class_default";
    /// "sends to": the Ingress or the HTTPRoute to a Service, the Gateway to the HTTPRoute.
    pub const EDGE_SENDS: &str = "reach.edge_sends";
    /// "sends to port {port}": the Ingress to a port of a Service.
    pub const EDGE_SENDS_PORT: &str = "reach.edge_sends_port";
    /// "class": the Ingress to its class.
    pub const EDGE_CLASS: &str = "reach.edge_class";
    /// "addresses": a Service to its EndpointSlices.
    pub const EDGE_ADDRESSES: &str = "reach.edge_addresses";
    /// "points to": an EndpointSlice to a Pod.
    pub const EDGE_POINTS: &str = "reach.edge_points";
    /// "selects": a Service to its Pods.
    pub const EDGE_SELECTS: &str = "reach.edge_selects";
    /// "selects the Pods of": a Service to the workload its Pods would come from.
    pub const EDGE_SELECTS_OF: &str = "reach.edge_selects_of";
    /// "Weight 0": the state of a Service that gets no request.
    pub const IDLE: &str = "reach.idle";
    /// "attached to": the HTTPRoute to a Gateway that is the cause.
    pub const EDGE_ATTACHED: &str = "reach.edge_attached";
    /// "sends through the listener {listener}": the Gateway to the HTTPRoute, through one
    /// listener.
    pub const EDGE_LISTENER: &str = "reach.edge_listener";
    /// "does not accept": the Gateway to an HTTPRoute it refuses.
    pub const EDGE_REFUSES: &str = "reach.edge_refuses";
    /// "+{count} Pods" (counted): counted: the Pods not drawn.
    pub const MORE_PODS: &str = "reach.more_pods";
    /// "+{count} Services" (counted): counted: the Services not drawn.
    pub const MORE_SERVICES: &str = "reach.more_services";

    /// "Ready Pods: {ready} of {pods}. Only those get requests": some Pods are not ready.
    pub const PARTLY_READY: &str = "reach.partly_ready";
    /// "Headless Service: its name gives the addresses of the Pods, without a common IP":
    /// `clusterIP: None`.
    pub const HEADLESS: &str = "reach.headless";
    /// "No selector: something else than Kubernetes writes its addresses. This is allowed": a
    /// Service without a selector.
    pub const NO_SELECTOR: &str = "reach.no_selector";
    /// "ExternalName: a DNS alias to {host}. Nothing behind it is in the cluster": a Service
    /// that is a DNS alias.
    pub const EXTERNAL_NAME: &str = "reach.external_name";
    /// "publishNotReadyAddresses: its Pods get requests even when they are not ready":
    /// `publishNotReadyAddresses`.
    pub const PUBLISHES: &str = "reach.publishes";
    /// "To check: a NetworkPolicy limits what comes in to these Pods ({names})": the
    /// NetworkPolicies of the Pods.
    pub const POLICIES: &str = "reach.policies";
    /// "{count} Pods that have ended match the selector: they get nothing" (counted):
    /// counted: the Pods of the selector that have ended.
    pub const ENDED: &str = "reach.ended";
    /// "The list of Pods may be out of date: what rests on it is a lead": the list of Pods is
    /// not live.
    pub const PODS_STALE: &str = "reach.pods_stale";
    /// "The app does not follow the Pods of the namespace {namespace}": the Pods of the
    /// namespace are not followed.
    pub const PODS_UNTRACKED: &str = "reach.pods_untracked";
    /// "{count} other Services were not followed" (counted): counted: the Services of the
    /// Ingress or of the HTTPRoute past the limit.
    pub const NOT_FOLLOWED: &str = "reach.not_followed";
    /// "{count} other Gateways were not followed" (counted): counted: the Gateways of the
    /// HTTPRoute past the limit.
    pub const GATEWAYS_NOT_FOLLOWED: &str = "reach.gateways_not_followed";
    /// "Also attached to {names}: not a Gateway, not followed": the parents of the HTTPRoute
    /// that are not a Gateway.
    pub const OTHER_PARENTS: &str = "reach.other_parents";
    /// "{step}: not checked, {verb} is refused on {resource}. To check the right: {command}":
    /// a step the cluster refused.
    pub const FORBIDDEN: &str = "reach.forbidden";
    /// "{step}: could not be read ({code}), another try in a moment": a step that could not
    /// be read.
    pub const FAILED: &str = "reach.failed";

    /// "Routes": the title of the block.
    pub const ROUTES: &str = "reach.routes";
    /// "{count} routes" (counted): counted: how many routes the break concerns.
    pub const ROUTE_COUNT: &str = "reach.route_count";
    /// "+{count} routes" (counted): counted: the routes not listed.
    pub const MORE_ROUTES: &str = "reach.more_routes";
    /// "not a Service": a route to something else than a Service.
    pub const RESOURCE_BACKEND: &str = "reach.resource_backend";
    /// "{to}, weight {weight}": a backend that is not alone in its rule.
    pub const WEIGHT: &str = "reach.weight";
    /// "{name} (not a Service)": a backend that is not a Service.
    pub const OTHER_BACKEND: &str = "reach.other_backend";
    /// "redirect": a rule that answers with a redirect.
    pub const REDIRECT: &str = "reach.redirect";
    /// "no backend": a rule that sends nowhere.
    pub const WITHOUT_BACKEND: &str = "reach.without_backend";
    /// "Open Gateway": the button that opens the Gateway that is the cause (its kind has a
    /// gender in some languages).
    pub const OPEN_GATEWAY: &str = "reach.open_gateway";
}

/// Every key of this file.
pub const ALL_KEYS: &[&str] = &[
    keys::READING,
    keys::WAITING,
    keys::GONE,
    keys::READ_AT,
    keys::CHECKED,
    keys::FINE,
    keys::FINE_PARTLY,
    keys::CLASS_MISSING,
    keys::NO_CLASS,
    keys::NO_INGRESS_ADDRESS,
    keys::TLS_MISSING,
    keys::SERVICE_MISSING,
    keys::PORT_MISSING,
    keys::NO_ADDRESS,
    keys::NO_POD,
    keys::SCALED,
    keys::NOT_CREATED,
    keys::NOT_READY,
    keys::TARGET_UNKNOWN,
    keys::TARGET_UNDECLARED,
    keys::NO_ENDPOINT,
    keys::CLASS_MISSING_WHY,
    keys::TLS_MISSING_WHY,
    keys::SERVICE_MISSING_WHY,
    keys::PORT_MISSING_WHY,
    keys::NO_ADDRESS_WHY,
    keys::NO_POD_WHY,
    keys::NAMESPACE_EMPTY,
    keys::NEAR,
    keys::NEAR_WITHOUT,
    keys::NEAR_ALIKE,
    keys::SCALED_WHY,
    keys::NOT_CREATED_WHY,
    keys::NOT_READY_WHY,
    keys::TARGET_UNKNOWN_WHY,
    keys::TARGET_NONE_WHY,
    keys::NO_ENDPOINT_WHY,
    keys::MISSING,
    keys::WITHOUT_ADDRESS,
    keys::READY,
    keys::PODS_READY,
    keys::REPLICAS,
    keys::SELECTS,
    keys::ADDRESSES,
    keys::CLASS,
    keys::CLASS_DEFAULT,
    keys::EDGE_SENDS,
    keys::EDGE_SENDS_PORT,
    keys::EDGE_CLASS,
    keys::EDGE_ADDRESSES,
    keys::EDGE_POINTS,
    keys::EDGE_SELECTS,
    keys::EDGE_SELECTS_OF,
    keys::MORE_PODS,
    keys::MORE_SERVICES,
    keys::PARTLY_READY,
    keys::HEADLESS,
    keys::NO_SELECTOR,
    keys::EXTERNAL_NAME,
    keys::PUBLISHES,
    keys::POLICIES,
    keys::ENDED,
    keys::PODS_STALE,
    keys::PODS_UNTRACKED,
    keys::NOT_FOLLOWED,
    keys::FORBIDDEN,
    keys::FAILED,
    keys::ROUTES,
    keys::ROUTE_COUNT,
    keys::MORE_ROUTES,
    keys::RESOURCE_BACKEND,
    keys::GATEWAY_MISSING,
    keys::GATEWAY_CLASS_MISSING,
    keys::GATEWAY_NOT_READY,
    keys::LISTENER_NOT_READY,
    keys::ROUTE_NOT_ACCEPTED,
    keys::ROUTE_UNANSWERED,
    keys::NO_GATEWAY,
    keys::BACKEND_REFUSED,
    keys::RULES_LEFT_OUT,
    keys::RULE_WITHOUT_BACKEND,
    keys::NOT_GRANTED,
    keys::GATEWAY_MISSING_WHY,
    keys::GATEWAY_CLASS_MISSING_WHY,
    keys::CONTROLLER_SAYS,
    keys::NOT_ALLOWED_WHY,
    keys::HOSTNAME_WHY,
    keys::LISTENER_MISSING_WHY,
    keys::ROUTE_UNANSWERED_WHY,
    keys::NO_GATEWAY_WHY,
    keys::RULE_WITHOUT_BACKEND_WHY,
    keys::NOT_GRANTED_WHY,
    keys::IDLE,
    keys::EDGE_ATTACHED,
    keys::EDGE_LISTENER,
    keys::EDGE_REFUSES,
    keys::GATEWAYS_NOT_FOLLOWED,
    keys::OTHER_PARENTS,
    keys::WEIGHT,
    keys::OTHER_BACKEND,
    keys::REDIRECT,
    keys::WITHOUT_BACKEND,
    keys::OPEN_GATEWAY,
];
