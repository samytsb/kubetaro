//! The three queries for a group of namespaces, and how a Pod tells which workload it is of
//! ([`owner_of`]).
//!
//! A Prometheus does not keep who owned a Pod: its name says it, without the end Kubernetes
//! invents. The query and the app cut that end the same way, so that what the Prometheus adds
//! up under a label is what the app looks for, the Pods that are gone included.

use kd_api::sizing::SIZING_DAYS;

use crate::usage_history::{CONTAINERS, INVENTED, literal, string};

/// The letters of [`INVENTED`].
const INVENTED_LETTERS: &[u8] = b"bcdfghjklmnpqrstvwxz2456789";

/// The longest name Kubernetes gives a Pod it completes: a longer start was cut, and the end
/// cannot be told from it.
const LONGEST: usize = 63;

/// What is kept of such a name: before the hash of a ReplicaSet, its dash and five letters.
const KEPT: usize = 47;

/// The label the queries add.
const OWNER: &str = "owner";

/// The Pod of a Job that a CronJob made (`backup-29512345-x7k2p`): its number is the minute it
/// was due. There may be thousands of them in a week, and none is on the page. No hash of a
/// ReplicaSet starts with a 2 or a 3.
const CRON_PODS: &str = ".+-[23][0-9]{7}-";

/// The workload the name of a Pod tells: `r/web` for `web-7d9f8b6c5d-x2x4z` (a Deployment),
/// `d/agent` for `agent-x2x4z` (a DaemonSet), `s/db` for `db-0` (a StatefulSet), `l/` and its
/// start for a name that may have been cut. `None`: nobody completed it.
///
/// It is the last of the replacements of [`with_owner`] that matches.
pub(super) fn owner_of(pod: &str) -> Option<String> {
    if pod.len() == LONGEST {
        return pod.get(..KEPT).map(|start| format!("l/{start}"));
    }
    let (start, end) = pod.rsplit_once('-')?;
    let invented = |text: &str| {
        text.bytes()
            .all(|letter| INVENTED_LETTERS.contains(&letter))
    };
    if start.is_empty() || end.is_empty() {
        return None;
    }
    if end.len() == 5 && invented(end) {
        return Some(match start.rsplit_once('-') {
            Some((name, hash))
                if !name.is_empty() && (5..=10).contains(&hash.len()) && invented(hash) =>
            {
                format!("r/{name}")
            }
            _ => format!("d/{start}"),
        });
    }
    end.bytes()
        .all(|letter| letter.is_ascii_digit())
        .then(|| format!("s/{start}"))
}

/// `series` with the label [`OWNER`], from its label `pod`. A replacement that does not match
/// leaves the label as it is, so the last one that matches wins.
fn with_owner(series: &str) -> String {
    let rules = [
        ("s", "(.+)-[0-9]+".to_string()),
        ("d", format!("(.+)-{INVENTED}{{5}}")),
        ("r", format!("(.+)-{INVENTED}{{5,10}}-{INVENTED}{{5}}")),
        ("l", format!("(.{{{KEPT}}}).{{{}}}", LONGEST - KEPT)),
    ];
    rules
        .iter()
        .fold(series.to_string(), |series, (mark, pattern)| {
            format!(
                r#"label_replace({series}, "{OWNER}", "{mark}/$1", "pod", {})"#,
                string(pattern)
            )
        })
}

/// The selector of the containers of `namespaces`.
fn selector(namespaces: &[String]) -> String {
    let namespace = match namespaces {
        [one] => format!("={}", string(one)),
        many => {
            let names: Vec<String> = many.iter().map(|name| literal(name)).collect();
            format!("=~{}", string(&names.join("|")))
        }
    };
    let cron = string(&format!("{CRON_PODS}{INVENTED}{{5}}"));
    format!("{CONTAINERS}, namespace{namespace}, pod!~{cron}")
}

/// The highest of the Pods of each workload, for each of its containers.
fn highest(series: &str) -> String {
    format!(
        "max by (cluster, namespace, {OWNER}, container) ({})",
        with_owner(series)
    )
}

/// One of the queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Asked {
    /// The peak of the memory, in bytes.
    Peak,
    /// The hours seen.
    Hours,
    /// The cores used, that the busiest Pod goes over 5 % of the time.
    Cpu,
}

impl Asked {
    /// The queries, the lightest first.
    pub(super) const ALL: [Asked; 3] = [Asked::Peak, Asked::Hours, Asked::Cpu];

    /// Its text for `namespaces`.
    pub(super) fn query(self, namespaces: &[String]) -> String {
        let labels = selector(namespaces);
        let memory = "container_memory_working_set_bytes";
        let once = "max by (cluster, namespace, pod, container)";
        match self {
            Asked::Peak => highest(&format!(
                "{once} (max_over_time({memory}{{{labels}}}[{SIZING_DAYS}d]))"
            )),
            Asked::Hours => format!(
                "count_over_time(({})[{SIZING_DAYS}d:1h])",
                highest(&format!("{once} ({memory}{{{labels}}})"))
            ),
            // A counter is kept once per container, whatever number of times it was read.
            Asked::Cpu => format!(
                "quantile_over_time(0.95, ({})[{SIZING_DAYS}d:5m])",
                highest(&format!(
                    "{once} (rate(container_cpu_usage_seconds_total{{{labels}}}[5m]))"
                ))
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn the_name_of_a_pod_tells_its_workload() {
        let long = format!("{}-7d9f8b6c5dx2x4z", "a".repeat(47));
        assert_eq!(long.len(), 63);
        for (pod, owner) in [
            ("web-7d9f8b6c5d-x2x4z", Some("r/web")),
            ("shop-web-v1-5f7c4-x2x4z", Some("r/shop-web-v1")),
            ("agent-x2x4z", Some("d/agent")),
            ("node-exporter-x2x4z", Some("d/node-exporter")),
            // Only digits, as a DaemonSet may get: not the Pod 24 567 of a StatefulSet.
            ("agent-24567", Some("d/agent")),
            ("db-0", Some("s/db")),
            ("db-v1-12", Some("s/db-v1")),
            // `y` and the vowels are never invented.
            ("x-proxy-x2x4z", Some("d/x-proxy")),
            ("kube-apiserver-control-plane", None),
            ("web", None),
            ("-x2x4z", None),
            ("", None),
        ] {
            assert_eq!(owner_of(pod).as_deref(), owner, "{pod}");
        }
        assert_eq!(owner_of(&long), Some(format!("l/{}", "a".repeat(47))));
        // A name cut in the middle of a letter is not one of Kubernetes.
        assert_eq!(
            owner_of(&format!("{}é{}", "a".repeat(46), "b".repeat(15))),
            None
        );
    }

    #[test]
    fn the_app_and_the_query_know_the_same_letters() {
        let letters = INVENTED.trim_start_matches('[').trim_end_matches(']');
        assert_eq!(letters.as_bytes(), INVENTED_LETTERS);
    }

    #[test]
    fn the_query_cuts_the_same_ends() {
        let query = with_owner("x");
        let at = |pattern: &str| {
            query
                .find(pattern)
                .unwrap_or_else(|| panic!("{pattern} in {query}"))
        };
        // The outermost, written last, wins: as in `owner_of`.
        let order = [
            at(r#""s/$1", "pod", "(.+)-[0-9]+""#),
            at(r#""d/$1", "pod", "(.+)-[bcdfghjklmnpqrstvwxz2456789]{5}""#),
            at(r#""r/$1", "pod", "(.+)-[bcdfghjklmnpqrstvwxz2456789]{5,10}-[bcd"#),
            at(r#""l/$1", "pod", "(.{47}).{16}""#),
        ];
        assert!(order.is_sorted(), "{query}");
        assert!(query.starts_with("label_replace(label_replace("));
    }

    #[test]
    fn a_group_of_namespaces_is_one_selector() {
        assert!(selector(&names(&["shop"])).contains(r#", namespace="shop", pod!~"#));
        assert!(selector(&names(&["shop", "web"])).contains(r#"namespace=~"shop|web""#));
        // A name never leaves its text.
        assert!(
            selector(&names(&["a.b", r#"x"} or up"#]))
                .contains(r#"namespace=~"a\\.b|x\"\\} or up""#)
        );
        // Neither the container that holds the network of a Pod nor the Pods of a CronJob.
        let one = selector(&names(&["shop"]));
        assert!(one.starts_with(r#"container!="", container!="POD""#));
        assert!(one.contains(r#"pod!~".+-[23][0-9]{7}-[bcdf"#));
    }

    #[test]
    fn the_prometheus_works_the_week_out() {
        let namespaces = names(&["shop"]);
        let peak = Asked::Peak.query(&namespaces);
        assert!(peak.starts_with("max by (cluster, namespace, owner, container) (label_replace("));
        assert!(peak.contains("max_over_time(container_memory_working_set_bytes{"));
        assert!(peak.contains("[7d])"));
        let hours = Asked::Hours.query(&namespaces);
        assert!(hours.starts_with("count_over_time((max by"));
        assert!(hours.ends_with("[7d:1h])"));
        let cpu = Asked::Cpu.query(&namespaces);
        assert!(cpu.starts_with("quantile_over_time(0.95, (max by"));
        assert!(cpu.contains("rate(container_cpu_usage_seconds_total{"));
        assert!(cpu.ends_with("[7d:5m])"));
        for query in [peak, hours, cpu] {
            assert_eq!(
                query.matches('(').count(),
                query.matches(')').count(),
                "{query}"
            );
        }
    }
}
