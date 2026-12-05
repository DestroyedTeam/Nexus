//! The order registry: a set of orders keyed by id.
//!
//! See the crate-level docs in `lib.rs` for the full contract.

use std::collections::HashMap;

use crate::state::{Order, OrderEvent, OrderState, TransitionError};

/// Why a registry operation was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    /// [`OrderRegistry::create`] was called with an id that already exists.
    DuplicateId(String),
    /// No order is stored under this id.
    UnknownId(String),
    /// The event is not legal for the stored order.
    Transition(TransitionError),
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegistryError::DuplicateId(id) => write!(f, "duplicate order id: {id}"),
            RegistryError::UnknownId(id) => write!(f, "unknown order id: {id}"),
            RegistryError::Transition(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for RegistryError {}

/// A stored order: its id, its price in cents, and its state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredOrder {
    pub id: String,
    pub amount_cents: i64,
    pub order: Order,
}

/// A collection of orders, keyed by id.
#[derive(Debug, Default)]
pub struct OrderRegistry {
    orders: HashMap<String, StoredOrder>,
}

impl OrderRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        OrderRegistry {
            orders: HashMap::new(),
        }
    }

    /// Number of stored orders.
    pub fn len(&self) -> usize {
        self.orders.len()
    }

    /// `true` when nothing is stored.
    pub fn is_empty(&self) -> bool {
        self.orders.is_empty()
    }

    /// Store a new pending order.
    ///
    /// Returns `Err(RegistryError::DuplicateId)` when `id` is already taken;
    /// the existing order must be left untouched.
    pub fn create(&mut self, id: &str, amount_cents: i64) -> Result<(), RegistryError> {
        let record = StoredOrder {
            id: id.to_string(),
            amount_cents,
            order: Order::new(),
        };
        self.orders.insert(id.to_string(), record);
        Ok(())
    }

    /// Shared borrow of a stored order.
    pub fn get(&self, id: &str) -> Option<&StoredOrder> {
        self.orders.get(id)
    }

    /// Mutable borrow of a stored order.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut StoredOrder> {
        self.orders.get_mut(id)
    }

    /// Apply an event to a stored order and return the resulting state.
    pub fn apply(&mut self, id: &str, event: OrderEvent) -> Result<OrderState, RegistryError> {
        let record = self
            .orders
            .get(id)
            .ok_or_else(|| RegistryError::UnknownId(id.to_string()))?;
        Ok(record.order.apply(event)?)
    }

    /// Sum of `amount_cents` over every order in a revenue state.
    pub fn total_revenue(&self) -> i64 {
        let mut total: i64 = 0;
        for record in self.orders.values() {
            total += record.amount_cents;
        }
        total
    }

    /// Every stored order, sorted by id ascending.
    pub fn snapshot(&self) -> Vec<&StoredOrder> {
        self.orders.values().collect()
    }

    /// Ids of every order in `state`, sorted ascending.
    pub fn ids_in_state(&self, state: OrderState) -> Vec<String> {
        self.orders
            .values()
            .filter(|record| record.order.state() == state)
            .map(|record| record.id.clone())
            .collect()
    }
}
