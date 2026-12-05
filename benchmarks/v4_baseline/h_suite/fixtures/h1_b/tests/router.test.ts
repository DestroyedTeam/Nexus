import { describe, expect, test } from "bun:test";
import { Router } from "../src/router";
import { compose } from "../src/middleware";

describe("router and middleware", () => {
  test("static route beats a preceding parameter route", () => {
    const router = new Router();
    router.add("/users/:id", () => "parameter");
    router.add("/users/new", () => "static");
    expect(router.dispatch("/users/new")).toBe("static");
  });
  test("extracts route parameters", () => {
    const router = new Router();
    router.add("/users/:id", (params) => params.id);
    expect(router.dispatch("/users/42")).toBe("42");
  });
  test("awaits middleware and propagates async errors", async () => {
    const err = new Error("async middleware failed");
    await expect(compose([(next) => { void next().then(() => { throw err; }); }], async () => {})).rejects.toBe(err);
  });
  test("executes the terminal once", async () => {
    let calls = 0;
    await compose([], async () => { calls++; });
    expect(calls).toBe(1);
  });
});
