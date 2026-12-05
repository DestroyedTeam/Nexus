/**
 * Core domain types. This package is the single source of truth for the
 * domain model and the event payload shapes.
 */

export interface User {
  id: string;
  name: string;
}

export interface Order {
  id: string;
  userId: string;
  total: number;
}

/** The complete map of domain event names to their payload types. */
export type AppEvents = {
  "user.created": User;
  "order.placed": Order;
};

let seq = 0;

/** Deterministic, monotonically increasing id generator (no randomness). */
export function newId(prefix: string): string {
  seq += 1;
  return `${prefix}-${seq}`;
}
