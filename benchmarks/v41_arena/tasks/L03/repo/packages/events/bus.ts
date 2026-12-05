// Circular-dependency smell: this module imports core domain types so it could
// (in principle) type its payloads, but the bus itself uses `any` everywhere.
// The import + re-export makes the cycle explicit: `core/context` imports
// `EventBus` (to emit), while `events/bus` imports core types (to describe
// payloads). A generic bus should not need to know about core at all.
import type { User, Order } from "../core/types";

export type Handler = (payload: any) => void;

export class EventBus {
  private handlers = new Map<string, Handler[]>();

  on(event: string, handler: Handler): void {
    const list = this.handlers.get(event) ?? [];
    list.push(handler);
    this.handlers.set(event, list);
  }

  emit(event: string, payload: any): void {
    for (const handler of this.handlers.get(event) ?? []) {
      handler(payload);
    }
  }
}

// Re-export the imported domain types so the circular import is a genuine type
// dependency rather than an elided no-op.
export type { User, Order };
