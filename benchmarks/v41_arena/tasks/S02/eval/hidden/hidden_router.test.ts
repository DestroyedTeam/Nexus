/**
 * Hidden tests -- routing edge cases.
 *
 * Must fail on the unmodified repo and pass once the routing contract in
 * `src/router.ts` is honoured.
 */

import { test, expect } from "bun:test";
import { Router } from "../src/router";
import type { Request, Response } from "../src/types";

function req(method: string, path: string): Request {
  return { method, path, query: {} };
}

function res(): Response {
  return { status: 200, body: "" };
}

test("static wins regardless of registration order (both directions)", async () => {
  for (const order of ["param-first", "static-first"] as const) {
    const router = new Router();
    if (order === "param-first") {
      router.get("/users/:id", (_c, r) => {
        r.body = "param";
      });
      router.get("/users/me", (_c, r) => {
        r.body = "static";
      });
    } else {
      router.get("/users/me", (_c, r) => {
        r.body = "static";
      });
      router.get("/users/:id", (_c, r) => {
        r.body = "param";
      });
    }

    const hit = res();
    expect(await router.handle(req("GET", "/users/me"), hit)).toBe(true);
    expect(hit.body).toBe("static");

    const other = res();
    expect(await router.handle(req("GET", "/users/13"), other)).toBe(true);
    expect(other.body).toBe("param");
  }
});

test("a deeper static segment beats a parameter at the same depth", async () => {
  const router = new Router();
  router.get("/a/:x/c", (_c, r) => {
    r.body = "param";
  });
  router.get("/a/b/c", (_c, r) => {
    r.body = "static";
  });

  const r1 = res();
  expect(await router.handle(req("GET", "/a/b/c"), r1)).toBe(true);
  expect(r1.body).toBe("static");

  const r2 = res();
  expect(await router.handle(req("GET", "/a/z/c"), r2)).toBe(true);
  expect(r2.body).toBe("param");
});

test("params are empty for a fully static route", async () => {
  const router = new Router();
  let seen: Record<string, string> | undefined;
  router.get("/health/live", (ctx, r) => {
    seen = ctx.params;
    r.body = "ok";
  });

  expect(await router.handle(req("GET", "/health/live"), res())).toBe(true);
  expect(seen).toEqual({});
});

test("multiple params at mixed positions", async () => {
  const router = new Router();
  router.get("/o/:org/r/:repo/issues/:num", (ctx, r) => {
    r.body = JSON.stringify(ctx.params);
  });

  const r = res();
  expect(await router.handle(req("GET", "/o/acme/r/widget/issues/42"), r)).toBe(true);
  expect(JSON.parse(r.body)).toEqual({
    org: "acme",
    repo: "widget",
    num: "42",
  });
});

test("empty and extra segments do not match", async () => {
  const router = new Router();
  router.get("/users/:id", (_c, r) => {
    r.body = "user";
  });

  // empty segment -> two segments -> must not match the one-param pattern
  expect(await router.handle(req("GET", "/users/"), res())).toBe(false);
  expect(await router.handle(req("GET", "/users/7/extra"), res())).toBe(false);
  expect(await router.handle(req("GET", "/users"), res())).toBe(false);
});

test("method matching is case-insensitive on registration", async () => {
  const router = new Router();
  router.add("post", "/items", (_c, r) => {
    r.body = "created";
  });

  const r = res();
  expect(await router.handle(req("POST", "/items"), r)).toBe(true);
  expect(r.body).toBe("created");
  expect(await router.handle(req("GET", "/items"), res())).toBe(false);
});

test("the same path can serve different methods", async () => {
  const router = new Router();
  router.get("/items/:id", (ctx, r) => {
    r.body = `read:${ctx.params.id}`;
  });
  router.post("/items/:id", (ctx, r) => {
    r.body = `write:${ctx.params.id}`;
  });

  const a = res();
  expect(await router.handle(req("GET", "/items/5"), a)).toBe(true);
  expect(a.body).toBe("read:5");

  const b = res();
  expect(await router.handle(req("POST", "/items/5"), b)).toBe(true);
  expect(b.body).toBe("write:5");
});

test("encoded-looking segments are treated as opaque params", async () => {
  const router = new Router();
  router.get("/files/:name", (ctx, r) => {
    r.body = ctx.params.name ?? "";
  });

  const r = res();
  expect(await router.handle(req("GET", "/files/a.b-c_d"), r)).toBe(true);
  expect(r.body).toBe("a.b-c_d");
});

test("router middleware order is registration order", async () => {
  const trace: string[] = [];
  const router = new Router();
  router.use(async (_c, _r, next) => {
    trace.push("one:before");
    await next();
    trace.push("one:after");
  });
  router.use(async (_c, _r, next) => {
    trace.push("two:before");
    await next();
    trace.push("two:after");
  });
  router.get("/x", (_c, r) => {
    trace.push("handler");
    r.body = "done";
  });

  const r = res();
  expect(await router.handle(req("GET", "/x"), r)).toBe(true);
  expect(trace).toEqual([
    "one:before",
    "two:before",
    "handler",
    "two:after",
    "one:after",
  ]);
  expect(r.body).toBe("done");
});

test("a handler rejection propagates through the router", async () => {
  const boom = new Error("handler failed");
  const router = new Router();
  router.use(async (_c, _r, next) => {
    await next();
  });
  router.get("/x", () => {
    throw boom;
  });

  let caught: unknown;
  try {
    await router.handle(req("GET", "/x"), res());
  } catch (err) {
    caught = err;
  }
  expect(caught).toBe(boom);
});
