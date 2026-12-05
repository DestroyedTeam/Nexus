//! Hidden tests -- state machine edge cases.
//!
//! Must fail to compile (or fail) on the unmodified repo and pass once the
//! contract in `lib.rs` is honoured.

use order_fsm::{Order, OrderEvent, OrderState, TransitionError};

const ALL_EVENTS: [OrderEvent; 5] = [
    OrderEvent::Pay,
    OrderEvent::Ship,
    OrderEvent::Deliver,
    OrderEvent::Cancel,
    OrderEvent::Refund,
];

/// The complete legal transition table from the crate docs.
fn legal_target(from: OrderState, event: OrderEvent) -> Option<OrderState> {
    match (from, event) {
        (OrderState::Pending, OrderEvent::Pay) => Some(OrderState::Paid),
        (OrderState::Pending, OrderEvent::Cancel) => Some(OrderState::Cancelled),
        (OrderState::Paid, OrderEvent::Ship) => Some(OrderState::Shipped),
        (OrderState::Paid, OrderEvent::Refund) => Some(OrderState::Refunded),
        (OrderState::Shipped, OrderEvent::Deliver) => Some(OrderState::Delivered),
        _ => None,
    }
}

/// Drive a fresh order into `target` using only legal transitions.
fn order_in(target: OrderState) -> Order {
    let mut order = Order::new();
    match target {
        OrderState::Pending => {}
        OrderState::Paid => {
            order.apply(OrderEvent::Pay).unwrap();
        }
        OrderState::Shipped => {
            order.apply(OrderEvent::Pay).unwrap();
            order.apply(OrderEvent::Ship).unwrap();
        }
        OrderState::Delivered => {
            order.apply(OrderEvent::Pay).unwrap();
            order.apply(OrderEvent::Ship).unwrap();
            order.apply(OrderEvent::Deliver).unwrap();
        }
        OrderState::Cancelled => {
            order.apply(OrderEvent::Cancel).unwrap();
        }
        OrderState::Refunded => {
            order.apply(OrderEvent::Pay).unwrap();
            order.apply(OrderEvent::Refund).unwrap();
        }
    }
    assert_eq!(order.state(), target);
    order
}

#[test]
fn every_illegal_pair_is_rejected_and_leaves_the_order_untouched() {
    for state in OrderState::ALL {
        for event in ALL_EVENTS {
            let mut order = order_in(state);
            let history_before = order.history().to_vec();

            match legal_target(state, event) {
                Some(expected) => {
                    assert_eq!(order.apply(event), Ok(expected), "{state} + {event}");
                    assert_eq!(order.state(), expected);
                    let mut expected_history = history_before.clone();
                    expected_history.push(expected);
                    assert_eq!(order.history(), &expected_history[..]);
                }
                None => {
                    assert_eq!(
                        order.apply(event),
                        Err(TransitionError::Illegal { from: state, event }),
                        "{state} + {event} must be rejected"
                    );
                    assert_eq!(order.state(), state, "{state} + {event} changed the state");
                    assert_eq!(
                        order.history(),
                        &history_before[..],
                        "{state} + {event} polluted the history"
                    );
                }
            }
        }
    }
}

#[test]
fn can_apply_matches_the_legal_table_exactly() {
    for state in OrderState::ALL {
        let order = order_in(state);
        for event in ALL_EVENTS {
            assert_eq!(
                order.can_apply(event),
                legal_target(state, event).is_some(),
                "can_apply mismatch for {state} + {event}"
            );
        }
    }
}

#[test]
fn the_legal_table_has_exactly_five_edges() {
    let mut legal = 0;
    for state in OrderState::ALL {
        for event in ALL_EVENTS {
            if legal_target(state, event).is_some() {
                legal += 1;
            }
        }
    }
    assert_eq!(legal, 5);
}

#[test]
fn ship_is_legal_from_paid() {
    let mut order = order_in(OrderState::Paid);
    assert_eq!(order.apply(OrderEvent::Ship), Ok(OrderState::Shipped));
}

#[test]
fn terminal_and_revenue_classification() {
    assert!(OrderState::Delivered.is_terminal());
    assert!(OrderState::Cancelled.is_terminal());
    assert!(OrderState::Refunded.is_terminal());
    assert!(!OrderState::Pending.is_terminal());
    assert!(!OrderState::Paid.is_terminal());
    assert!(!OrderState::Shipped.is_terminal());

    assert!(OrderState::Paid.is_revenue());
    assert!(OrderState::Shipped.is_revenue());
    assert!(OrderState::Delivered.is_revenue());
    assert!(!OrderState::Pending.is_revenue());
    assert!(!OrderState::Cancelled.is_revenue());
    assert!(!OrderState::Refunded.is_revenue());
}

#[test]
fn history_grows_by_one_per_successful_transition() {
    let mut order = Order::new();
    assert_eq!(order.history().len(), 1);

    order.apply(OrderEvent::Pay).unwrap();
    assert_eq!(order.history().len(), 2);

    for event in ALL_EVENTS {
        let _ = order.apply(event);
    }

    // Starting from Paid the loop applies Pay (rejected), Ship (-> Shipped),
    // Deliver (-> Delivered), then Cancel and Refund, both rejected.
    assert_eq!(order.state(), OrderState::Delivered);
    assert_eq!(
        order.history(),
        &[
            OrderState::Pending,
            OrderState::Paid,
            OrderState::Shipped,
            OrderState::Delivered
        ][..]
    );
}

#[test]
fn a_hundred_illegal_events_change_nothing() {
    let mut order = order_in(OrderState::Delivered);
    let before = order.history().to_vec();

    for _ in 0..100 {
        for event in ALL_EVENTS {
            assert!(order.apply(event).is_err());
        }
    }

    assert_eq!(order.state(), OrderState::Delivered);
    assert_eq!(order.history(), &before[..]);
}

#[test]
fn observe_and_advance_leaves_the_order_untouched_on_an_illegal_event() {
    let mut order = order_in(OrderState::Shipped);
    let history_before = order.history().to_vec();

    let (before, seen) = order.observe_and_advance(OrderEvent::Pay);

    assert_eq!(before, OrderState::Shipped);
    assert_eq!(seen, history_before);
    assert_eq!(order.state(), OrderState::Shipped);
    assert_eq!(order.history(), &history_before[..]);
}

#[test]
fn observe_and_advance_chains_correctly() {
    let mut order = Order::new();

    let (s1, h1) = order.observe_and_advance(OrderEvent::Pay);
    let (s2, h2) = order.observe_and_advance(OrderEvent::Ship);

    assert_eq!(s1, OrderState::Pending);
    assert_eq!(h1, vec![OrderState::Pending]);
    assert_eq!(s2, OrderState::Paid);
    assert_eq!(h2, vec![OrderState::Pending, OrderState::Paid]);
    assert_eq!(order.state(), OrderState::Shipped);
}

#[test]
fn default_order_equals_new_order() {
    let a: Order = Order::default();
    let b = Order::new();
    assert_eq!(a, b);
    assert_eq!(a.state(), OrderState::Pending);
    assert_eq!(a.history(), &[OrderState::Pending][..]);
}

#[test]
fn history_is_readable_while_another_shared_borrow_is_alive() {
    let order = order_in(OrderState::Paid);
    let first: &[OrderState] = order.history();
    let second: &[OrderState] = order.history();
    assert_eq!(first, second);
    assert_eq!(first.len(), 2);
}
