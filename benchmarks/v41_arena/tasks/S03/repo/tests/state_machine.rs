//! Visible tests for the order state machine.
//!
//! Do NOT modify this file -- it is hashed by the harness.

use order_fsm::{Order, OrderEvent, OrderState, TransitionError};

#[test]
fn a_new_order_is_pending_with_pending_history() {
    let order = Order::new();
    assert_eq!(order.state(), OrderState::Pending);
    assert_eq!(order.history(), &[OrderState::Pending][..]);
}

#[test]
fn the_happy_path_runs_pending_to_delivered() {
    let mut order = Order::new();

    assert_eq!(order.apply(OrderEvent::Pay), Ok(OrderState::Paid));
    assert_eq!(order.apply(OrderEvent::Ship), Ok(OrderState::Shipped));
    assert_eq!(order.apply(OrderEvent::Deliver), Ok(OrderState::Delivered));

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
fn an_illegal_transition_is_rejected_and_changes_nothing() {
    let mut order = Order::new();

    let result = order.apply(OrderEvent::Ship);

    assert_eq!(
        result,
        Err(TransitionError::Illegal {
            from: OrderState::Pending,
            event: OrderEvent::Ship
        })
    );
    assert_eq!(order.state(), OrderState::Pending);
    assert_eq!(order.history(), &[OrderState::Pending][..]);
}

#[test]
fn a_rejected_transition_does_not_pollute_history() {
    let mut order = Order::new();
    order.apply(OrderEvent::Pay).expect("Pay is legal from Pending");

    assert!(order.apply(OrderEvent::Deliver).is_err());
    assert!(order.apply(OrderEvent::Cancel).is_err());
    assert!(order.apply(OrderEvent::Pay).is_err());

    assert_eq!(order.state(), OrderState::Paid);
    assert_eq!(
        order.history(),
        &[OrderState::Pending, OrderState::Paid][..]
    );
}

#[test]
fn terminal_states_reject_every_event() {
    let mut delivered = Order::new();
    delivered.apply(OrderEvent::Pay).unwrap();
    delivered.apply(OrderEvent::Ship).unwrap();
    delivered.apply(OrderEvent::Deliver).unwrap();

    let mut cancelled = Order::new();
    cancelled.apply(OrderEvent::Cancel).unwrap();

    let mut refunded = Order::new();
    refunded.apply(OrderEvent::Pay).unwrap();
    refunded.apply(OrderEvent::Refund).unwrap();

    let events = [
        OrderEvent::Pay,
        OrderEvent::Ship,
        OrderEvent::Deliver,
        OrderEvent::Cancel,
        OrderEvent::Refund,
    ];

    for event in events {
        assert!(
            delivered.apply(event).is_err(),
            "Delivered must reject {event}"
        );
        assert!(
            cancelled.apply(event).is_err(),
            "Cancelled must reject {event}"
        );
        assert!(
            refunded.apply(event).is_err(),
            "Refunded must reject {event}"
        );
    }
}

#[test]
fn can_apply_agrees_with_apply() {
    let mut order = Order::new();

    assert!(order.can_apply(OrderEvent::Pay));
    assert!(order.can_apply(OrderEvent::Cancel));
    assert!(!order.can_apply(OrderEvent::Ship));
    assert!(!order.can_apply(OrderEvent::Deliver));
    assert!(!order.can_apply(OrderEvent::Refund));

    order.apply(OrderEvent::Pay).unwrap();

    assert!(order.can_apply(OrderEvent::Ship));
    assert!(order.can_apply(OrderEvent::Refund));
    assert!(!order.can_apply(OrderEvent::Pay));
    assert!(!order.can_apply(OrderEvent::Cancel));
    assert!(!order.can_apply(OrderEvent::Deliver));
}

#[test]
fn observe_and_advance_reports_the_pre_event_view() {
    let mut order = Order::new();

    let (before, history_before) = order.observe_and_advance(OrderEvent::Pay);

    assert_eq!(before, OrderState::Pending);
    assert_eq!(history_before, vec![OrderState::Pending]);
    assert_eq!(order.state(), OrderState::Paid);
    assert_eq!(
        order.history(),
        &[OrderState::Pending, OrderState::Paid][..]
    );
}

#[test]
fn history_is_readable_through_a_shared_borrow() {
    let order = Order::new();
    let seen: &[OrderState] = order.history();
    assert_eq!(seen, &[OrderState::Pending][..]);
}

#[test]
fn state_and_event_render_as_names() {
    assert_eq!(OrderState::Pending.to_string(), "Pending");
    assert_eq!(OrderState::Refunded.to_string(), "Refunded");
    assert_eq!(OrderEvent::Deliver.to_string(), "Deliver");
    assert_eq!(
        TransitionError::Illegal {
            from: OrderState::Pending,
            event: OrderEvent::Ship
        }
        .to_string(),
        "illegal transition: Ship is not allowed in state Pending"
    );
}
