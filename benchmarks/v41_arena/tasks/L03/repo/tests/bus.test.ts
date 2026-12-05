import { test, expect, describe } from "bun:test";
import { createApp } from "../packages/api/app";
import type { User, Order } from "../packages/core/types";

describe("event bus", () => {
  test("emits user.created to subscribers", () => {
    const app = createApp();
    const received: User[] = [];
    app.bus.on("user.created", (user) => received.push(user));
    const user = app.context.createUser("alice");
    expect(received).toHaveLength(1);
    expect(received[0]).toEqual(user);
  });

  test("emits order.placed with order payload", () => {
    const app = createApp();
    const received: Order[] = [];
    app.bus.on("order.placed", (order) => received.push(order));
    const order = app.context.placeOrder("u-1", 99.5);
    expect(received).toHaveLength(1);
    expect(received[0]).toEqual(order);
  });

  test("multiple subscribers all receive the event", () => {
    const app = createApp();
    let a = 0;
    let b = 0;
    app.bus.on("user.created", () => a++);
    app.bus.on("user.created", () => b++);
    app.context.createUser("bob");
    expect(a).toBe(1);
    expect(b).toBe(1);
  });
});
