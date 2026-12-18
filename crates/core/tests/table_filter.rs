//! Filter fixtures of the `table` module.

mod common;
mod table_support;

use table_support::{FilterCases, external_secrets_table, pods_table, read_cases, shown};

#[test]
fn pods_filter_fixtures() {
    let cases: FilterCases = read_cases("table/pods-filter.cases.yaml");
    let mut pods = pods_table("table/pods.state.yaml");
    for case in cases.cases {
        pods.set_filter(&case.filter);
        assert_eq!(shown(&mut pods), case.expected, "filter {:?}", case.filter);
        let view = pods.snapshot(1, 1);
        assert_eq!(view.filter, case.filter);
        assert_eq!(
            view.unfiltered_count, 9,
            "the filter never changes the row count"
        );
    }
}

#[test]
fn external_secrets_filter_fixtures() {
    let cases: FilterCases = read_cases("table/eso-filter.cases.yaml");
    let mut external_secrets = external_secrets_table("table/eso.state.yaml");
    for case in cases.cases {
        external_secrets.set_filter_with(&case.filter, &case.words);
        assert_eq!(
            shown(&mut external_secrets),
            case.expected,
            "filter {:?}",
            case.filter
        );
    }
}

#[test]
fn clearing_the_filter_shows_every_row_again() {
    let mut pods = pods_table("table/pods.state.yaml");
    pods.set_filter("crash");
    assert_eq!(shown(&mut pods).len(), 1);
    pods.set_filter("");
    assert_eq!(shown(&mut pods).len(), 9);
}

#[test]
fn rows_inserted_after_the_filter_are_filtered_too() {
    let mut pods = pods_table("table/pods.state.yaml");
    pods.set_filter("api");
    let mut row = pods
        .get(&table_support::pod_key("default/web-7f9"))
        .expect("web-7f9")
        .clone();
    row.key.name = "api-9".to_string();
    pods.upsert(row);
    assert_eq!(
        shown(&mut pods),
        [
            "default/api-9",
            "payments/api-0",
            "payments/api-1",
            "staging/api-0"
        ]
    );
}
