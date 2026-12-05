//! The order state machine.
//!
//! See the crate-level docs in `lib.rs` for the full contract.

use std::collections::HashMap;
use std::fmt;

/// Every state an order can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrderState {
    Pending,
    Paid,
    Shipped,
    Delivered,
    Cancelled,
    Refunded,
}

impl OrderState {
    /// Every state, in lifecycle order. Used by diagnostics and tests.
    pub const ALL: [OrderState; 6] = [
        OrderState::Pending,
        OrderState::Paid,
        OrderState::Shipped,
        OrderState::Delivered,
        OrderState::Cancelled,
        OrderState::Refunded,
    ];

    /// `true` for terminal states -- no event can leave them.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            OrderState::Delivered | OrderState::Cancelled | OrderState::Refunded
        )
    }

    /// `true` when the order has taken money that has not been returned.
    pub fn is_revenue(self) -> bool {
        matches!(
            self,
            OrderState::Paid | OrderState::Shipped | OrderState::Delivered
        )
    }
}

impl fmt::Display for OrderState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            OrderState::Pending => "Pending",
            OrderState::Paid => "Paid",
            OrderState::Shipped => "Shipped",
            OrderState::Delivered => "Delivered",
            OrderState::Cancelled => "Cancelled",
            OrderState::Refunded => "Refunded",
        };
        f.write_str(name)
    }
}

/// Events that drive the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrderEvent {
    Pay,
    Ship,
    Deliver,
    Cancel,
    Refund,
}

impl fmt::Display for OrderEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            OrderEvent::Pay => "Pay",
            OrderEvent::Ship => "Ship",
            OrderEvent::Deliver => "Deliver",
            OrderEvent::Cancel => "Cancel",
            OrderEvent::Refund => "Refund",
        };
        f.write_str(name)
    }
}

/// Why a transition was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionError {
    /// The event is not legal in the current state.
    Illegal {
        from: OrderState,
        event: OrderEvent,
    },
}

impl fmt::Display for TransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransitionError::Illegal { from, event } => {
                write!(
                    f,
                    "illegal transition: {event} is not allowed in state {from}"
                )
            }
        }
    }
}

impl std::error::Error for TransitionError {}

/// The state of a single order, plus the states it has been through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    state: OrderState,
    history: Vec<OrderState>,
}

impl Default for Order {
    fn default() -> Self {
        Self::new()
    }
}

impl Order {
    /// A fresh order in [`OrderState::Pending`].
    pub fn new() -> Self {
        Order {
            state: OrderState::Pending,
            history: vec![OrderState::Pending],
        }
    }

    /// The current state.
    pub fn state(&self) -> OrderState {
        self.state
    }

    /// Every state the order has been in, oldest first.
    ///
    /// Takes `&self` on purpose: reading history must not need mutable
    /// access, so callers can inspect an order while holding only a shared
    /// borrow.
    pub fn history(&self) -> &Vec<OrderState> {
        &self.history
    }

    /// Whether `event` is legal right now.
    pub fn can_apply(&self, event: OrderEvent) -> bool {
        self.next_state(event).is_some()
    }

    /// Apply one event.
    ///
    /// On `Err` the order is left exactly as it was.
    pub fn apply(&mut self, event: OrderEvent) -> Result<OrderState, TransitionError> {
        let next = self.next_state(event).unwrap_or(self.state);

        self.state = next;
        self.history.push(next);

        Ok(next)
    }

    /// Read the state and record a transition in one call.
    ///
    /// Implemented on the *mutable* receiver because it writes history.
    pub fn observe_and_advance(&mut self, event: OrderEvent) -> (OrderState, Vec<OrderState>) {
        let before = self.state();
        let history = self.history();
        let _ = self.apply(event);
        (before, history.clone())
    }

    /// The state `event` would lead to, or `None` when it is illegal.
    fn next_state(&self, event: OrderEvent) -> Option<OrderState> {
        let mut table: HashMap<(OrderState, OrderEvent), OrderState> = HashMap::new();
        table.insert((OrderState::Pending, OrderEvent::Pay), OrderState::Paid);
        table.insert(
            (OrderState::Pending, OrderEvent::Cancel),
            OrderState::Cancelled,
        );
        table.insert((OrderState::Paid, OrderEvent::Refund), OrderState::Refunded);
        table.insert(
            (OrderState::Shipped, OrderEvent::Deliver),
            OrderState::Delivered,
        );

        table.get(&(self.state, event)).copied()
    }
}
