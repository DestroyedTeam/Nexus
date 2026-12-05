//! Visible tests for the order registry.
//!
//! Do NOT modify this file -- it is hashed by the harness.

use order_fsm::{OrderEvent, OrderRegistry, OrderState, RegistryError};

#[test]
fn a_new_registry_is_empty() {
    let registry = OrderRegistry::new();
    assert!(registry.is_empty());
    assert_eq!(registry.len(), 0);
    assert_eq!(registry.total_revenue(), 0);
    assert!(registry.snapshot().is_empty());
}

#[test]
fn create_then_get_returns_a_pending_order() {
    let mut registry = OrderRegistry::new();
    registry.create("A-1", 2500).expect("first create succeeds");

    let stored = registry.get("A-1").expect("A-1 exists");
    assert_eq!(stored.id, "A-1");
    assert_eq!(stored.amount_cents, 2500);
    assert_eq!(stored.order.state(), OrderState::Pending);
    assert!(registry.get("nope").is_none());
}

#[test]
fn duplicate_ids_are_rejected_without_overwriting() {
    let mut registry = OrderRegistry::new();
    registry.create("A-1", 2500).unwrap();
    registry.apply("A-1", OrderEvent::Pay).unwrap();

    let err = registry
        .create("A-1", 9999)
        .expect_err("a duplicate id must be rejected");
    assert_eq!(err, RegistryError::DuplicateId("A-1".to_string()));

    let stored = registry.get("A-1").unwrap();
    assert_eq!(stored.amount_cents, 2500);
    assert_eq!(stored.order.state(), OrderState::Paid);
    assert_eq!(registry.len(), 1);
}

#[test]
fn apply_on_an_unknown_id_reports_unknown_id() {
    let mut registry = OrderRegistry::new();
    assert_eq!(
        registry.apply("ghost", OrderEvent::Pay),
        Err(RegistryError::UnknownId("ghost".to_string()))
    );
}

#[test]
fn apply_rejects_illegal_events_without_changing_the_order() {
    let mut registry = OrderRegistry::new();
    registry.create("A-1", 1000).unwrap();

    assert!(registry.apply("A-1", OrderEvent::Ship).is_err());

    let stored = registry.get("A-1").unwrap();
    assert_eq!(stored.order.state(), OrderState::Pending);
    assert_eq!(stored.order.history(), &[OrderState::Pending][..]);
}

#[test]
fn total_revenue_counts_only_revenue_states() {
    let mut registry = OrderRegistry::new();
    registry.create("pending", 100).unwrap();
    registry.create("paid", 200).unwrap();
    registry.create("shipped", 300).unwrap();
    registry.create("delivered", 400).unwrap();
    registry.create("cancelled", 500).unwrap();
    registry.create("refunded", 600).unwrap();

    registry.apply("paid", OrderEvent::Pay).unwrap();
    registry.apply("shipped", OrderEvent::Pay).unwrap();
    registry.apply("shipped", OrderEvent::Ship).unwrap();
    registry.apply("delivered", OrderEvent::Pay).unwrap();
    registry.apply("delivered", OrderEvent::Ship).unwrap();
    registry.apply("delivered", OrderEvent::Deliver).unwrap();
    registry.apply("cancelled", OrderEvent::Cancel).unwrap();
    registry.apply("refunded", OrderEvent::Pay).unwrap();
    registry.apply("refunded", OrderEvent::Refund).unwrap();

    assert_eq!(registry.total_revenue(), 900);
}

#[test]
fn snapshot_is_sorted_by_id_regardless_of_insertion_order() {
    let mut registry = OrderRegistry::new();
    for id in ["zulu", "alpha", "mike", "bravo"] {
        registry.create(id, 1).unwrap();
    }

    let ids: Vec<&str> = registry
        .snapshot()
        .iter()
        .map(|record| record.id.as_str())
        .collect();

    assert_eq!(ids, vec!["alpha", "bravo", "mike", "zulu"]);
}

#[test]
fn ids_in_state_is_sorted() {
    let mut registry = OrderRegistry::new();
    for id in ["c", "a", "b"] {
        registry.create(id, 1).unwrap();
    }
    registry.apply("c", OrderEvent::Pay).unwrap();
    registry.apply("a", OrderEvent::Pay).unwrap();

    assert_eq!(
        registry.ids_in_state(OrderState::Paid),
        vec!["a".to_string(), "c".to_string()]
    );
    assert_eq!(registry.ids_in_state(OrderState::Pending), vec!["b".to_string()]);
    assert!(registry.ids_in_state(OrderState::Delivered).is_empty());
}

#[test]
fn get_mut_can_drive_an_order_directly() {
    let mut registry = OrderRegistry::new();
    registry.create("A-1", 700).unwrap();

    {
        let stored = registry.get_mut("A-1").expect("A-1 exists");
        stored.order.apply(OrderEvent::Pay).unwrap();
    }

    assert_eq!(registry.get("A-1").unwrap().order.state(), OrderState::Paid);
    assert_eq!(registry.total_revenue(), 700);
}
