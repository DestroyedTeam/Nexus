//! Order lifecycle state machine and order registry.
//!
//! This crate is **pure `std`** -- it has no external dependencies, and it must
//! keep none. No `std::time`, no randomness, no reliance on `HashMap`
//! iteration order.
//!
//! # Contract
//!
//! ## States and legal transitions
//!
//! ```text
//! Pending --Pay--> Paid --Ship--> Shipped --Deliver--> Delivered
//! Pending --Cancel--> Cancelled
//! Paid    --Refund--> Refunded
//! ```
//!
//! That is the **complete** table. Every other `(state, event)` pair is
//! illegal and must be reported as
//! [`TransitionError::Illegal { from, event }`] -- never silently applied,
//! never silently ignored.
//!
//! ## [`Order`]
//!
//! * [`Order::new`] starts an order in [`OrderState::Pending`].
//! * [`Order::state`] returns the current state.
//! * [`Order::history`] returns `&[OrderState]`: every state the order has been
//!   in, oldest first, always starting with `Pending`. It takes `&self`, so
//!   history can be read while holding only a shared borrow.
//! * [`Order::can_apply`] reports whether an event is legal right now, without
//!   changing anything.
//! * [`Order::apply`] applies one event and returns the resulting state. On
//!   `Err` the order must be left **exactly** as it was -- no state change and
//!   no extra history entry.
//! * [`Order::observe_and_advance`] applies an event and returns
//!   `(state_before, history_before)` -- the state and the history as they were
//!   **before** the event. An illegal event must leave the order unchanged.
//! * The transition table must be an exhaustive `match` on `(state, event)`.
//!   Building a `HashMap` per call is wrong: `HashMap` iteration order is not
//!   deterministic.
//!
//! ## [`OrderRegistry`]
//!
//! * [`OrderRegistry::create`] returns `Err(RegistryError::DuplicateId)` for an
//!   id that already exists -- it must never overwrite an existing order.
//! * [`OrderRegistry::get`] borrows an order immutably,
//!   [`OrderRegistry::get_mut`] mutably.
//! * [`OrderRegistry::apply`] applies an event to a stored order and returns
//!   the new state, or `Err(RegistryError::UnknownId)` /
//!   `Err(RegistryError::Transition(..))`.
//! * [`OrderRegistry::total_revenue`] sums `amount_cents` over every order
//!   whose state is `Paid`, `Shipped` or `Delivered` -- `i64` cents, never a
//!   float. `Pending`, `Cancelled` and `Refunded` orders contribute nothing.
//! * [`OrderRegistry::snapshot`] returns every order **sorted by id,
//!   ascending**.
//! * [`OrderRegistry::ids_in_state`] returns matching ids **sorted
//!   ascending**.
//!
//! Both orderings must hold regardless of insertion order or hash seeds.

pub mod registry;
pub mod state;

pub use registry::{OrderRegistry, RegistryError, StoredOrder};
pub use state::{Order, OrderEvent, OrderState, TransitionError};
