import { test, expect, describe } from "bun:test";
import { createApp } from "../packages/api/app";

describe("hidden: event bus edge cases", () => {
  test("does not cross-contaminate events", () => {
    const app = createApp();
    let users = 0;
    let orders = 0;
    app.bus.on("user.created", () => users++);
    app.bus.on("order.placed", () => orders++);
    app.context.createUser("x");
    expect(users).toBe(1);
    expect(orders).toBe(0);
    app.context.placeOrder("u", 1);
    expect(users).toBe(1);
    expect(orders).toBe(1);
  });

  test("emit to unobserved event is a no-op", () => {
    const app = createApp();
    // no subscriber; must not throw
    app.bus.emit("order.placed", { id: "o-1", userId: "u", total: 5 });
  });

  test("payload is passed by reference", () => {
    const app = createApp();
    const got: unknown[] = [];
    app.bus.on("user.created", (user) => got.push(user));
    const user = app.context.createUser("carol");
    expect(got[0]).toBe(user);
  });

  test("all subscribers fire in order", () => {
    const app = createApp();
    const order: string[] = [];
    app.bus.on("user.created", () => order.push("first"));
    app.bus.on("user.created", () => order.push("second"));
    app.context.createUser("dave");
    expect(order).toEqual(["first", "second"]);
  });

  test("order payload carries correct fields", () => {
    const app = createApp();
    const got: { id: string; userId: string; total: number }[] = [];
    app.bus.on("order.placed", (order) => got.push(order));
    const order = app.context.placeOrder("u-9", 123.45);
    expect(got[0]).toEqual({ id: order.id, userId: "u-9", total: 123.45 });
  });

  test("multiple events accumulate independently", () => {
    const app = createApp();
    let count = 0;
    app.bus.on("user.created", () => count++);
    app.bus.on("order.placed", () => count++);
    app.context.createUser("a");
    app.context.createUser("b");
    app.context.placeOrder("a", 1);
    expect(count).toBe(3);
  });
});
