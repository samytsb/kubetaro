//! The Services that look like a Prometheus, for the user to pick one.
//!
//! One `LIST` of the Services of the cluster, as a `Table` with the metadata of the rows:
//! their names, their labels and the `Port(s)` cell. A Service is recognised by what the
//! usual stacks call it and by the port it answers on. The app picks none by itself.

use std::time::Duration;

use kd_api::usage_history::PrometheusTarget;
use kd_api::{Code, Params};
use serde_json::Value;

use super::{Unreadable, get, send};
use crate::live::ApiTransport;
use crate::overview::probe::percent_encode;
use crate::resources::{RawRow, TABLE_MEDIA_TYPE, TablePage, parse_table};

/// The Services of one page.
const PAGE_ROWS: u32 = 500;

/// The most pages read.
const MAX_PAGES: usize = 10;

/// The most bytes of one page.
const MAX_PAGE_BYTES: usize = 32 * 1024 * 1024;

/// The longest wait for one page.
const PAGE_DEADLINE: Duration = Duration::from_secs(30);

/// The most Services given.
const MAX_FOUND: usize = 20;

/// Lists the Services that look like a Prometheus, the most likely first.
pub async fn find_prometheus(
    transport: &dyn ApiTransport,
) -> Result<Vec<PrometheusTarget>, Unreadable> {
    let failed = |code: Code| Unreadable {
        code: match code {
            Code::UsageHistoryTimeout | Code::UsageHistoryTooLarge => {
                Code::UsageHistorySearchFailed
            }
            code => code,
        },
        params: Params::new(),
    };
    let mut found: Vec<(Stack, PrometheusTarget)> = Vec::new();
    let mut next = String::new();
    for _ in 0..MAX_PAGES {
        let path = format!("/api/v1/services?limit={PAGE_ROWS}&includeObject=Metadata{next}");
        let request =
            get(&path, TABLE_MEDIA_TYPE).ok_or_else(|| failed(Code::UsageHistorySearchFailed))?;
        let (status, body) =
            send(transport, request, MAX_PAGE_BYTES, PAGE_DEADLINE, failed).await?;
        if !status.is_success() {
            return Err(failed(match status.as_u16() {
                401 => Code::AuthUnauthorized,
                403 => Code::UsageHistorySearchForbidden,
                429 => Code::WatchThrottled,
                _ => Code::UsageHistorySearchFailed,
            }));
        }
        let page = parse_table(&body).map_err(|_| failed(Code::UsageHistorySearchFailed))?;
        found.extend(prometheus_of(&page));
        match page.continue_token {
            Some(token) if !token.is_empty() => {
                next = format!("&continue={}", percent_encode(&token));
            }
            _ => break,
        }
    }
    found.sort();
    found.dedup();
    Ok(found
        .into_iter()
        .map(|(_, target)| target)
        .take(MAX_FOUND)
        .collect())
}

/// What a Service that looks like a Prometheus belongs to, the most likely first: the
/// server of this cluster, then what gathers several of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stack {
    /// A Prometheus of its own: kube-prometheus-stack, kube-prometheus, the chart of
    /// Prometheus.
    Prometheus,
    /// The Service the Prometheus Operator makes for every Prometheus of a namespace.
    Operated,
    /// VictoriaMetrics, one server.
    VmSingle,
    /// VictoriaMetrics, several servers.
    VmSelect,
    /// The query of Thanos.
    Thanos,
}

impl Stack {
    /// The ports it answers queries on, the usual one first.
    fn ports(self) -> &'static [u16] {
        match self {
            Stack::Prometheus | Stack::Operated => &[9090, 80],
            Stack::VmSingle => &[8428, 8429, 80],
            Stack::VmSelect => &[8481],
            Stack::Thanos => &[9090, 10902, 80],
        }
    }

    /// The prefix of its paths.
    fn path(self) -> &'static str {
        match self {
            Stack::VmSelect => "select/0/prometheus",
            _ => "",
        }
    }

    /// What the Service of `row` belongs to, by its name and its labels.
    fn of(row: &RawRow) -> Option<Stack> {
        let name = row.meta.name.as_str();
        let label = |wanted: &str| {
            row.meta
                .labels
                .iter()
                .find(|(key, _)| key == wanted)
                .map_or("", |(_, value)| value.as_str())
        };
        let app = [label("app.kubernetes.io/name"), label("app")];
        let component = [label("app.kubernetes.io/component"), label("component")];
        let is = |wanted: &str| app.contains(&wanted) || component.contains(&wanted);
        let named = |wanted: &str| name == wanted || name.ends_with(&format!("-{wanted}"));

        if name == "prometheus-operated" || label("operated-prometheus") == "true" {
            return Some(Stack::Operated);
        }
        if is("vmsingle") || is("victoria-metrics-single") || name.starts_with("vmsingle-") {
            return Some(Stack::VmSingle);
        }
        if is("vmselect") || named("vmselect") || name.starts_with("vmselect-") {
            return Some(Stack::VmSelect);
        }
        let thanos = is("thanos") && (is("query") || is("query-frontend"));
        if thanos
            || is("thanos-query")
            || is("thanos-query-frontend")
            || named("thanos-query")
            || named("thanos-query-frontend")
        {
            return Some(Stack::Thanos);
        }
        // The other parts of a stack wear its labels too: its Alertmanager, its exporters.
        let server = component
            .iter()
            .all(|part| matches!(*part, "" | "server" | "prometheus"));
        let prometheus = is("prometheus") || is("kube-prometheus-stack-prometheus");
        (server
            && (prometheus
                || named("prometheus")
                || named("prometheus-server")
                || name == "prometheus-k8s"))
            .then_some(Stack::Prometheus)
    }
}

/// The Services of `page` that look like a Prometheus.
fn prometheus_of(page: &TablePage) -> Vec<(Stack, PrometheusTarget)> {
    let Some(columns) = &page.columns else {
        return Vec::new();
    };
    let column = |name: &str| columns.iter().position(|column| column.name == name);
    let (Some(ports), kind) = (column("Port(s)"), column("Type")) else {
        return Vec::new();
    };
    page.rows
        .iter()
        .filter_map(|row| {
            let cell = |index: usize| row.cells.get(index).and_then(Value::as_str);
            // It stands for a host outside the cluster: the app talks to none.
            if kind.and_then(cell) == Some("ExternalName") {
                return None;
            }
            let stack = Stack::of(row)?;
            let open = open_ports(cell(ports)?);
            let port = stack.ports().iter().find(|port| open.contains(port))?;
            let target = PrometheusTarget {
                namespace: row.meta.namespace.clone()?,
                service: row.meta.name.clone(),
                port: port.to_string(),
                path: stack.path().to_string(),
            };
            target.is_valid().then_some((stack, target))
        })
        .collect()
}

/// The TCP ports of a `Port(s)` cell: `80:31234/TCP,9090/TCP`.
fn open_ports(cell: &str) -> Vec<u16> {
    cell.split(',')
        .filter_map(|port| {
            let port = port.trim().strip_suffix("/TCP")?;
            port.split(':').next()?.parse().ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ports_of_a_cell_are_read() {
        assert_eq!(open_ports("9090/TCP,8080/TCP"), [9090, 8080]);
        assert_eq!(open_ports("80:31234/TCP, 53/UDP"), [80]);
        assert!(open_ports("<none>").is_empty());
    }
}
