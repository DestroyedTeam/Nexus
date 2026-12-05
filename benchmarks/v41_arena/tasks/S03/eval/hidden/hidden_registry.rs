//! Hidden tests -- registry edge cases.
//!
//! Must fail on the unmodified repo and pass once the contract in `lib.rs` is
//! honoured.

use order_fsm::{OrderEvent, OrderRegistry, OrderState, RegistryError};

#[test]
fn snapshot_is_sorted_for_every_permutation_of_five_ids() {
    // Every permutation of these ids, inserted in that order, must still
    // snapshot sorted. A HashMap whose iteration order leaks through will
    // fail at least one of these.
    let ids = ["e", "d", "c", "b", "a"];
    let perms = permutations(&ids);

    assert_eq!(perms.len(), 120);

    for perm in perms {
        let mut registry = OrderRegistry::new();
        for (i, id) in perm.iter().enumerate() {
            registry.create(id, i as i64).unwrap();
        }

        let seen: Vec<&str> = registry
            .snapshot()
            .iter()
            .map(|record| record.id.as_str())
            .collect();
        assert_eq!(seen, vec!["a", "b", "c", "d", "e"], "insertion order {perm:?}");

        let pending = registry.ids_in_state(OrderState::Pending);
        assert_eq!(
            pending,
            vec!["a", "b", "c", "d", "e"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>(),
            "ids_in_state order for insertion {perm:?}"
        );
    }
}

#[test]
fn ids_in_state_is_sorted_after_mixed_transitions() {
    let mut registry = OrderRegistry::new();
    for id in ["k9", "k1", "k5", "k3", "k7", "k2"] {
        registry.create(id, 10).unwrap();
    }
    for id in ["k9", "k1", "k5", "k3"] {
        registry.apply(id, OrderEvent::Pay).unwrap();
    }
    registry.apply("k9", OrderEvent::Ship).unwrap();

    assert_eq!(
        registry.ids_in_state(OrderState::Paid),
        vec!["k1", "k3", "k5"]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        registry.ids_in_state(OrderState::Shipped),
        vec!["k9".to_string()]
    );
    assert_eq!(
        registry.ids_in_state(OrderState::Pending),
        vec!["k2", "k7"]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    );
}

#[test]
fn revenue_tracks_state_changes() {
    let mut registry = OrderRegistry::new();
    registry.create("a", 1_000).unwrap();
    registry.create("b", 2_000).unwrap();
    registry.create("c", 4_000).unwrap();

    assert_eq!(registry.total_revenue(), 0);

    registry.apply("a", OrderEvent::Pay).unwrap();
    assert_eq!(registry.total_revenue(), 1_000);

    registry.apply("b", OrderEvent::Pay).unwrap();
    assert_eq!(registry.total_revenue(), 3_000);

    registry.apply("c", OrderEvent::Pay).unwrap();
    registry.apply("c", OrderEvent::Ship).unwrap();
    registry.apply("c", OrderEvent::Deliver).unwrap();
    assert_eq!(registry.total_revenue(), 7_000);

    // `Refund` is only legal from `Paid`; it removes the order from revenue.
    registry.apply("b", OrderEvent::Refund).unwrap();
    assert_eq!(registry.total_revenue(), 5_000);
    assert_eq!(registry.get("b").unwrap().order.state(), OrderState::Refunded);
}

#[test]
fn cancelled_orders_never_count_as_revenue() {
    let mut registry = OrderRegistry::new();
    registry.create("x", 9_999).unwrap();
    registry.apply("x", OrderEvent::Cancel).unwrap();

    assert_eq!(registry.total_revenue(), 0);
    assert_eq!(registry.get("x").unwrap().order.state(), OrderState::Cancelled);
}

#[test]
fn large_amounts_stay_exact_i64() {
    let mut registry = OrderRegistry::new();
    registry.create("big", 9_007_199_254_740_993).unwrap();
    registry.create("small", 1).unwrap();
    registry.apply("big", OrderEvent::Pay).unwrap();
    registry.apply("small", OrderEvent::Pay).unwrap();

    // A float accumulator would lose the +1 here.
    assert_eq!(registry.total_revenue(), 9_007_199_254_740_994);
}

#[test]
fn negative_amounts_are_stored_verbatim() {
    let mut registry = OrderRegistry::new();
    registry.create("credit", -500).unwrap();
    registry.apply("credit", OrderEvent::Pay).unwrap();

    assert_eq!(registry.get("credit").unwrap().amount_cents, -500);
    assert_eq!(registry.total_revenue(), -500);
}

#[test]
fn duplicate_create_keeps_the_original_state_and_amount() {
    let mut registry = OrderRegistry::new();
    registry.create("dup", 123).unwrap();
    registry.apply("dup", OrderEvent::Pay).unwrap();

    assert_eq!(
        registry.create("dup", 456),
        Err(RegistryError::DuplicateId("dup".to_string()))
    );
    assert_eq!(
        registry.create("dup", 123),
        Err(RegistryError::DuplicateId("dup".to_string()))
    );

    let stored = registry.get("dup").unwrap();
    assert_eq!(stored.amount_cents, 123);
    assert_eq!(stored.order.state(), OrderState::Paid);
    assert_eq!(
        stored.order.history(),
        &[OrderState::Pending, OrderState::Paid][..]
    );
    assert_eq!(registry.len(), 1);
}

#[test]
fn apply_reports_unknown_id_then_works_once_created() {
    let mut registry = OrderRegistry::new();

    assert_eq!(
        registry.apply("later", OrderEvent::Pay),
        Err(RegistryError::UnknownId("later".to_string()))
    );

    registry.create("later", 50).unwrap();
    assert_eq!(
        registry.apply("later", OrderEvent::Pay),
        Ok(OrderState::Paid)
    );
}

#[test]
fn a_rejected_registry_event_is_reported_as_a_transition_error() {
    let mut registry = OrderRegistry::new();
    registry.create("a", 1).unwrap();

    match registry.apply("a", OrderEvent::Deliver) {
        Err(RegistryError::Transition(_)) => {}
        other => panic!("expected a Transition error, got {other:?}"),
    }

    assert_eq!(registry.get("a").unwrap().order.state(), OrderState::Pending);
}

#[test]
fn an_empty_id_is_still_a_valid_key() {
    let mut registry = OrderRegistry::new();
    registry.create("", 1).unwrap();

    assert_eq!(registry.len(), 1);
    assert!(registry.get("").is_some());
    assert_eq!(
        registry.create("", 2),
        Err(RegistryError::DuplicateId(String::new()))
    );
}

#[test]
fn snapshot_reports_every_stored_field() {
    let mut registry = OrderRegistry::new();
    registry.create("b", 20).unwrap();
    registry.create("a", 10).unwrap();
    registry.apply("a", OrderEvent::Pay).unwrap();

    let snap = registry.snapshot();
    assert_eq!(snap.len(), 2);

    assert_eq!(snap[0].id, "a");
    assert_eq!(snap[0].amount_cents, 10);
    assert_eq!(snap[0].order.state(), OrderState::Paid);

    assert_eq!(snap[1].id, "b");
    assert_eq!(snap[1].amount_cents, 20);
    assert_eq!(snap[1].order.state(), OrderState::Pending);
}

#[test]
fn a_shared_borrow_and_a_later_mutable_borrow_do_not_conflict() {
    let mut registry = OrderRegistry::new();
    registry.create("a", 10).unwrap();
    registry.create("b", 20).unwrap();

    {
        let seen: Vec<&str> = registry
            .snapshot()
            .iter()
            .map(|record| record.id.as_str())
            .collect();
        assert_eq!(seen, vec!["a", "b"]);
    }

    registry.apply("a", OrderEvent::Pay).unwrap();

    let total: i64 = registry.snapshot().iter().map(|r| r.amount_cents).sum();
    assert_eq!(total, 30);
}

/// All permutations of `items`, generated deterministically (Heap's algorithm).
fn permutations(items: &[&'static str]) -> Vec<Vec<&'static str>> {
    let mut out: Vec<Vec<&'static str>> = Vec::new();
    let mut current: Vec<&'static str> = items.to_vec();
    heap(&mut current, 0, &mut out);
    out.sort();
    out.dedup();
    out
}

fn heap(items: &mut Vec<&'static str>, k: usize, out: &mut Vec<Vec<&'static str>>) {
    if k == items.len() {
        out.push(items.clone());
        return;
    }
    for i in k..items.len() {
        items.swap(k, i);
        heap(items, k + 1, out);
        items.swap(k, i);
    }
}
