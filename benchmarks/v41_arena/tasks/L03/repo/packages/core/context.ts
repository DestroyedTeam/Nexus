import { EventBus } from "../events/bus";
import type { User, Order } from "./types";

/**
 * Application context: holds domain operations that emit events through a bus.
 *
 * BUG: this module imports `EventBus` from the `events` package, while
 * `events/bus.ts` imports domain types back from `core`. That is a circular
 * dependency between the two packages.
 */
export class AppContext {
  constructor(private readonly bus: EventBus) {}

  createUser(name: string): User {
    const user: User = { id: "u-" + name, name };
    // BUG: wrong event name (underscore) — subscribers listening for
    // "user.created" never receive this event.
    this.bus.emit("user_created", user);
    return user;
  }

  placeOrder(userId: string, total: number): Order {
    const order: Order = { id: "o-" + userId + "-" + total, userId, total };
    // BUG: wrong event name (underscore).
    this.bus.emit("order_placed", order);
    return order;
  }
}
