import { EventBus } from "../events/bus";
import { AppContext } from "../core/context";
import type { AppEvents } from "../core/types";

/**
 * Public API facade that wires `core` and `events` together.
 *
 * This module is written against the *intended* type-safe, generic API. It does
 * not compile until the bus becomes generic (`EventBus<Events>`).
 */
export interface App {
  bus: EventBus<AppEvents>;
  context: AppContext;
}

export function createApp(): App {
  const bus = new EventBus<AppEvents>();
  const context = new AppContext(bus);
  return { bus, context };
}
