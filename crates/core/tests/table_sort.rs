//! Sort fixtures of the `table` module: default sort (severity, then namespace, then
//! name) and a sort by each column.

mod common;
mod table_support;

use kd_api::view::SortSpec;
use table_support::{SortCases, external_secrets_table, pods_table, read_cases, shown};

#[test]
fn pods_sort_fixtures() {
    let cases: SortCases = read_cases("table/pods-sort.cases.yaml");
    let mut pods = pods_table("table/pods.state.yaml");
    for case in cases.cases {
        pods.set_sort(case.sort);
        assert_eq!(shown(&mut pods), case.expected, "sort {:?}", case.sort);
        assert_eq!(pods.snapshot(1, 1).sort, case.sort);
    }
}

#[test]
fn external_secrets_sort_fixtures() {
    let cases: SortCases = read_cases("table/eso-sort.cases.yaml");
    let mut external_secrets = external_secrets_table("table/eso.state.yaml");
    for case in cases.cases {
        external_secrets.set_sort(case.sort);
        assert_eq!(
            shown(&mut external_secrets),
            case.expected,
            "sort {:?}",
            case.sort
        );
    }
}

#[test]
fn a_new_table_uses_the_default_sort() {
    let mut pods = pods_table("table/pods.state.yaml");
    assert_eq!(pods.sort(), SortSpec::default());
    let cases: SortCases = read_cases("table/pods-sort.cases.yaml");
    let default_case = cases
        .cases
        .iter()
        .find(|case| case.sort == SortSpec::default())
        .expect("a default sort case");
    assert_eq!(shown(&mut pods), default_case.expected);
}

#[test]
fn filter_and_sort_combine() {
    let mut pods = pods_table("table/pods.state.yaml");
    pods.set_filter("payments");
    pods.set_sort(SortSpec {
        column: kd_api::view::SortColumn::Restarts,
        direction: kd_api::view::SortDirection::Ascending,
    });
    assert_eq!(
        shown(&mut pods),
        ["payments/api-0", "payments/worker-1", "payments/api-1"]
    );
}
