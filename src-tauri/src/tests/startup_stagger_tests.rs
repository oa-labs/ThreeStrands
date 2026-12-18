use super::stagger_startup;
use std::time::Duration;

fn accounts(keys: &[&str]) -> Vec<(String, ())> {
    keys.iter().map(|key| (key.to_string(), ())).collect()
}

fn schedule(keys: &[&str], primary: &str) -> Vec<(String, u64)> {
    stagger_startup(accounts(keys), primary, Duration::from_millis(1_500))
        .into_iter()
        .map(|(key, (), delay)| (key, delay.as_millis() as u64))
        .collect()
}

#[test]
fn the_primary_account_starts_first_and_immediately() {
    assert_eq!(
        schedule(&["a", "b", "c", "d", "e"], "a"),
        [
            ("a", 0),
            ("b", 1_500),
            ("c", 3_000),
            ("d", 4_500),
            ("e", 6_000)
        ]
        .map(|(key, delay)| (key.to_string(), delay))
    );
}

#[test]
fn a_primary_that_is_not_first_in_the_catalog_still_goes_first() {
    assert_eq!(
        schedule(&["a", "b", "c"], "c"),
        [("c", 0), ("a", 1_500), ("b", 3_000)].map(|(key, delay)| (key.to_string(), delay))
    );
}

#[test]
fn a_single_account_has_no_delay_and_an_absent_primary_keeps_catalog_order() {
    assert_eq!(schedule(&["only"], "only"), vec![("only".to_string(), 0)]);
    assert_eq!(
        schedule(&["a", "b"], "missing"),
        [("a", 0), ("b", 1_500)].map(|(key, delay)| (key.to_string(), delay))
    );
    assert!(schedule(&[], "a").is_empty());
}
