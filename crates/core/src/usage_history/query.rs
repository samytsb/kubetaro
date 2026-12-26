//! What the app asks a Prometheus: the object ([`Subject`]), the period ([`Grid`]) and the
//! two queries ([`cpu_query`], [`memory_query`]).
//!
//! Every name of the cluster goes through [`string`] or [`literal`]: a name can neither end
//! the text it is in nor mean anything in a regular expression.

use kd_api::overview::OverviewRange;
use kd_api::time::DurationMillis;
use kd_api::usage_history::step_ms;
use kd_api::{ObjectKey, UnixMillis};

/// The letters of the ends Kubernetes invents for the name of a Pod or a ReplicaSet
/// (`k8s.io/apimachinery/pkg/util/rand`): no vowel, and nothing that looks like one.
pub(crate) const INVENTED: &str = "[bcdfghjklmnpqrstvwxz2456789]";

/// The longest start of a Pod name that Kubernetes completes: it cuts a longer one before it
/// adds five letters.
const LONGEST_START: usize = 58;

/// The longest hash of a Pod template, and the dash after it.
const HASH_AND_DASH: usize = 11;

/// What the curves are about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    /// Every Pod of `namespace` whose name matches: one Pod, or those a workload has and
    /// had.
    Pods {
        /// The namespace.
        namespace: String,
        /// The selector of the label `pod`: `="web-0"` or `=~"web-[0-9]+"`.
        pod: String,
    },
    /// A Node.
    Node {
        /// Its name.
        name: String,
    },
    /// The volume of a PersistentVolumeClaim: the bytes used on it (M23), neither CPU nor
    /// memory.
    Claim {
        /// The namespace.
        namespace: String,
        /// The claim.
        name: String,
    },
}

impl Subject {
    /// The subject of the object `key`, a `kind_name` (`Deployment`); `None` for a kind that
    /// runs nothing.
    ///
    /// The Pods of a workload are known by their names, the way its controller names them.
    /// The ones that are gone count too, which no selector of the API server could do.
    pub fn of(key: &ObjectKey, kind_name: &str) -> Option<Subject> {
        let name = key.name.as_str();
        if name.is_empty() {
            return None;
        }
        if kind_name == "Node" {
            return Some(Subject::Node {
                name: name.to_string(),
            });
        }
        if kind_name == "PersistentVolumeClaim" {
            return Some(Subject::Claim {
                namespace: key.namespace.clone().filter(|name| !name.is_empty())?,
                name: name.to_string(),
            });
        }
        let pod = match kind_name {
            "Pod" => format!("={}", string(name)),
            "Deployment" => matching(&deployment_pods(name)),
            "ReplicaSet" | "DaemonSet" => matching(&completed(name)),
            "StatefulSet" => matching(&format!("{}-[0-9]+", literal(name))),
            "Job" => matching(&job_pods(name)),
            _ => return None,
        };
        Some(Subject::Pods {
            namespace: key.namespace.clone().filter(|name| !name.is_empty())?,
            pod,
        })
    }
}

/// `<deployment>-<hash>-<five letters>`. A long name leaves no room for the whole hash.
fn deployment_pods(name: &str) -> String {
    let start = format!("{name}-");
    if start.len() + HASH_AND_DASH <= LONGEST_START {
        return format!("{}{INVENTED}{{5,10}}-{INVENTED}{{5}}", literal(&start));
    }
    format!(
        "{}[-bcdfghjklmnpqrstvwxz2456789]{{0,{HASH_AND_DASH}}}{INVENTED}{{5}}",
        literal(cut(&start))
    )
}

/// `<owner>-<five letters>`.
fn completed(name: &str) -> String {
    let start = format!("{name}-");
    format!("{}{INVENTED}{{5}}", literal(cut(&start)))
}

/// `<job>-<five letters>`, with the number of the Pod before them in an indexed Job.
fn job_pods(name: &str) -> String {
    let start = format!("{name}-");
    if start.len() > LONGEST_START {
        return completed(name);
    }
    format!("{}([0-9]+-)?{INVENTED}{{5}}", literal(&start))
}

fn matching(pattern: &str) -> String {
    format!("=~{}", string(pattern))
}

/// `start` as Kubernetes cuts it. The names of Kubernetes are ASCII; any other text is cut
/// between two letters.
fn cut(start: &str) -> &str {
    let mut end = start.len().min(LONGEST_START);
    while !start.is_char_boundary(end) {
        end -= 1;
    }
    &start[..end]
}

/// `text` as a string of PromQL, quotes included.
pub(crate) fn string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for letter in text.chars() {
        match letter {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            letter if letter.is_control() => {
                quoted.push_str(&format!("\\U{:08x}", u32::from(letter)));
            }
            letter => quoted.push(letter),
        }
    }
    quoted.push('"');
    quoted
}

/// `text` in a regular expression, where every letter means itself (RE2, as Go's
/// `regexp.QuoteMeta`).
pub(crate) fn literal(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len());
    for letter in text.chars() {
        if r"\.+*?()|[]{}^$".contains(letter) {
            quoted.push('\\');
        }
        quoted.push(letter);
    }
    quoted
}

/// The instants asked for. They fall on whole steps, so that two reads of a period give the
/// same points and the server can reuse its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    /// The first.
    pub start: UnixMillis,
    /// The last, at most a step ago.
    pub end: UnixMillis,
    /// The time between two.
    pub step: DurationMillis,
}

impl Grid {
    /// The instants of `range` that ends `now`.
    pub fn over(range: OverviewRange, now: UnixMillis) -> Grid {
        let step = step_ms(range);
        let end = now.div_euclid(step) * step;
        Grid {
            start: end.saturating_sub(length_ms(range)),
            end,
            step,
        }
    }
}

const HOUR_MS: DurationMillis = 60 * 60_000;

/// How long `range` lasts.
fn length_ms(range: OverviewRange) -> DurationMillis {
    match range {
        OverviewRange::Hour => HOUR_MS,
        OverviewRange::Day => 24 * HOUR_MS,
        OverviewRange::Week => 7 * 24 * HOUR_MS,
    }
}

/// The cores used, the mean over each step. Over the last hour the mean is over four
/// minutes: a rate needs two samples, and a Prometheus may take one every two minutes.
///
/// A counter is kept once per container, whatever number of times it was read (two
/// Prometheus side by side, two Services of the kubelet), and a container that started again
/// has another `id`.
pub fn cpu_query(subject: &Subject, range: OverviewRange) -> String {
    let window = match range {
        OverviewRange::Hour => "4m",
        OverviewRange::Day => "10m",
        OverviewRange::Week => "1h",
    };
    total(
        subject,
        "cluster, namespace, pod, container, id",
        |labels| format!("rate(container_cpu_usage_seconds_total{{{labels}}}[{window}])"),
    )
}

/// The bytes used, the highest of each step.
pub fn memory_query(subject: &Subject, range: OverviewRange) -> String {
    let now = total(subject, "cluster, namespace, pod, container", |labels| {
        format!("container_memory_working_set_bytes{{{labels}}}")
    });
    match range {
        OverviewRange::Hour => now,
        OverviewRange::Day => format!("max_over_time(({now})[10m:1m])"),
        OverviewRange::Week => format!("max_over_time(({now})[1h:2m])"),
    }
}

/// The containers, without the one that only holds the network of a Pod.
pub(crate) const CONTAINERS: &str = r#"container!="", container!="POD""#;

/// The sum of the containers of `subject`, by cluster. `measure` gives what one measures
/// from its labels, `once` the labels that tell two measures apart.
///
/// For a Node, the whole Node (`id="/"`) comes with it, when this Prometheus keeps it. Its
/// name is in `node` or, with the settings Prometheus itself documents, in `instance`.
fn total(subject: &Subject, once: &str, measure: impl Fn(&str) -> String) -> String {
    let sum = |labels: &str| {
        format!(
            "sum by (cluster) (max by ({once}) ({}))",
            measure(&format!("{CONTAINERS}, {labels}"))
        )
    };
    match subject {
        Subject::Pods { namespace, pod } => {
            sum(&format!("namespace={}, pod{pod}", string(namespace)))
        }
        // A volume uses neither: nobody asks.
        Subject::Claim { .. } => String::new(),
        Subject::Node { name } => {
            let name = string(name);
            let whole = |label: &str| {
                format!(
                    "max by (cluster, id) ({})",
                    measure(&format!(r#"id="/", {label}={name}"#))
                )
            };
            format!(
                "{} or {} or {} or {}",
                whole("node"),
                whole("instance"),
                sum(&format!("node={name}")),
                sum(&format!("instance={name}")),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use kd_api::Kind;
    use kd_api::resources::ResourceId;

    use super::*;

    fn key(kind: Kind, namespace: Option<&str>, name: &str) -> ObjectKey {
        ObjectKey {
            kind,
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
        }
    }

    fn workload(kind_name: &str, name: &str) -> String {
        let kind = Kind::Resource(ResourceId::of("apps", "deployments"));
        match Subject::of(&key(kind, Some("shop"), name), kind_name) {
            Some(Subject::Pods { namespace, pod }) => {
                assert_eq!(namespace, "shop");
                pod
            }
            other => panic!("{kind_name}: {other:?}"),
        }
    }

    #[test]
    fn a_pod_is_asked_by_its_name() {
        let pod = Subject::of(&key(Kind::Pod, Some("shop"), "web-0"), "Pod").expect("a Pod");
        assert_eq!(
            cpu_query(&pod, OverviewRange::Hour),
            r#"sum by (cluster) (max by (cluster, namespace, pod, container, id) (rate(container_cpu_usage_seconds_total{container!="", container!="POD", namespace="shop", pod="web-0"}[4m])))"#
        );
        assert_eq!(
            memory_query(&pod, OverviewRange::Hour),
            r#"sum by (cluster) (max by (cluster, namespace, pod, container) (container_memory_working_set_bytes{container!="", container!="POD", namespace="shop", pod="web-0"}))"#
        );
        assert!(memory_query(&pod, OverviewRange::Day).starts_with("max_over_time((sum by"));
        assert!(memory_query(&pod, OverviewRange::Week).ends_with(")[1h:2m])"));
    }

    #[test]
    fn the_pods_of_a_workload_are_known_by_their_names() {
        assert_eq!(
            workload("Deployment", "web"),
            r#"=~"web-[bcdfghjklmnpqrstvwxz2456789]{5,10}-[bcdfghjklmnpqrstvwxz2456789]{5}""#
        );
        assert_eq!(
            workload("DaemonSet", "agent"),
            r#"=~"agent-[bcdfghjklmnpqrstvwxz2456789]{5}""#
        );
        assert_eq!(workload("StatefulSet", "db"), r#"=~"db-[0-9]+""#);
        assert_eq!(
            workload("Job", "backup"),
            r#"=~"backup-([0-9]+-)?[bcdfghjklmnpqrstvwxz2456789]{5}""#
        );
        let kind = Kind::Resource(ResourceId::of("", "configmaps"));
        assert_eq!(
            Subject::of(&key(kind, Some("shop"), "web"), "ConfigMap"),
            None
        );
        // A workload lives in a namespace: without one it would match those of all.
        assert_eq!(Subject::of(&key(kind, None, "web"), "Deployment"), None);
    }

    #[test]
    fn a_long_name_is_cut_the_way_kubernetes_does() {
        let name = "a".repeat(46);
        assert!(workload("Deployment", &name).contains("{5,10}-"));
        // One more letter, and the start of the longest hash no longer fits.
        let name = "a".repeat(47);
        let pods = workload("Deployment", &name);
        assert!(pods.contains(&format!("{name}-[-bcd")), "{pods}");
        assert!(pods.contains("{0,11}"), "{pods}");
        for kind in ["Deployment", "ReplicaSet", "DaemonSet", "Job"] {
            let pods = workload(kind, &"a".repeat(80));
            assert!(pods.contains(&format!("\"{}[", "a".repeat(58))), "{pods}");
        }
    }

    #[test]
    fn a_name_never_leaves_its_text() {
        // Kubernetes refuses most of these; the app does not count on it.
        assert_eq!(string("web"), r#""web""#);
        assert_eq!(string(r#"a"} or up{x=""#), r#""a\"} or up{x=\"""#);
        assert_eq!(string("a\\"), r#""a\\""#);
        assert_eq!(string("a\nb\u{1}"), r#""a\nb\U00000001""#);
        assert_eq!(string("café"), r#""café""#);
        assert_eq!(literal("web.v1.2"), r"web\.v1\.2");
        assert_eq!(
            literal(".*|(a)[b]{2}^$?+\\"),
            r"\.\*\|\(a\)\[b\]\{2\}\^\$\?\+\\"
        );
        // A dot of a name is a dot: the backslash of the expression is itself quoted.
        assert_eq!(workload("StatefulSet", "db.v1"), r#"=~"db\\.v1-[0-9]+""#);
        assert_eq!(
            workload("StatefulSet", r#"x"} or vector(1) #"#),
            r#"=~"x\"\\} or vector\\(1\\) #-[0-9]+""#
        );
        assert_eq!(cut(&"é".repeat(40)).len(), 58);
        assert_eq!(cut(&format!("a{}", "é".repeat(40))).len(), 57);
    }

    #[test]
    fn a_node_is_asked_whole_then_by_its_containers() {
        let node = Subject::of(
            &key(
                Kind::Resource(ResourceId::of("", "nodes")),
                None,
                "ip-10-0-1-7.eu-west-3.compute.internal",
            ),
            "Node",
        )
        .expect("a Node");
        let query = cpu_query(&node, OverviewRange::Day);
        let parts: Vec<&str> = query.split(" or ").collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(
            parts[0],
            r#"max by (cluster, id) (rate(container_cpu_usage_seconds_total{id="/", node="ip-10-0-1-7.eu-west-3.compute.internal"}[10m]))"#
        );
        assert!(parts[1].contains(r#"id="/", instance="ip-10"#));
        assert!(parts[2].starts_with("sum by (cluster) ("));
        assert!(parts[3].contains("instance="));
    }

    #[test]
    fn the_instants_fall_on_whole_steps() {
        let now = 1_794_681_061_234;
        let hour = Grid::over(OverviewRange::Hour, now);
        assert_eq!(hour.step, 60_000);
        assert_eq!(hour.end % 60_000, 0);
        assert!(now - hour.end < 60_000);
        assert_eq!((hour.end - hour.start) / hour.step, 60);
        let day = Grid::over(OverviewRange::Day, now);
        assert_eq!((day.end - day.start) / day.step, 144);
        let week = Grid::over(OverviewRange::Week, now);
        assert_eq!((week.end - week.start) / week.step, 168);
    }
}
