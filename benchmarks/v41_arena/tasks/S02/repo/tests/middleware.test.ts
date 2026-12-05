/**
 * Visible tests for middleware composition.
 *
 * Do NOT modify this file -- it is hashed by the harness.
 */

import { test, expect } from "bun:test";
import { compose } from "../src/middleware";
import { Router } from "../src/router";
import type { Middleware, Request, Response, RouteContext } from "../src/types";

function req(method: string, path: string): Request {
  return { method, path, query: {} };
}

function res(): Response {
  return { status: 200, body: "" };
}

function ctx(path = "/"): RouteContext {
  return { request: req("GET", path), params: {} };
}

function recorder(trace: string[], name: string): Middleware {
  return async (_ctx, _res, next) => {
    trace.push(`${name}:before`);
    await next();
    trace.push(`${name}:after`);
  };
}

test("middleware runs in order around the handler", async () => {
  const trace: string[] = [];
  const chain = compose(
    [recorder(trace, "a"), recorder(trace, "b")],
    () => {
      trace.push("handler");
    },
  );

  await chain(ctx(), res());
  expect(trace).toEqual([
    "a:before",
    "b:before",
    "handler",
    "b:after",
    "a:after",
  ]);
});

test("a sync handler that throws rejects the composed chain", async () => {
  const boom = new Error("handler exploded");
  const chain = compose([], () => {
    throw boom;
  });

  let caught: unknown;
  try {
    await chain(ctx(), res());
  } catch (err) {
    caught = err;
  }
  expect(caught).toBe(boom);
});

test("an async middleware rejection propagates", async () => {
  const boom = new Error("auth failed");
  const failing: Middleware = async () => {
    throw boom;
  };
  const chain = compose([failing], () => {
    throw new Error("handler must never run");
  });

  let caught: unknown;
  try {
    await chain(ctx(), res());
  } catch (err) {
    caught = err;
  }
  expect(caught).toBe(boom);
});

test("async work before next() completes before the handler", async () => {
  const trace: string[] = [];
  const slow: Middleware = async (_ctx, _res, next) => {
    trace.push("mw:start");
    await Promise.resolve();
    trace.push("mw:ready");
    await next();
  };
  const chain = compose([slow], () => {
    trace.push("handler");
  });

  await chain(ctx(), res());
  expect(trace).toEqual(["mw:start", "mw:ready", "handler"]);
});

test("a middleware that never calls next() short-circuits", async () => {
  let handlerRan = false;
  const blocker: Middleware = (_ctx, r) => {
    r.status = 401;
    r.body = "unauthorized";
  };
  const chain = compose([blocker], () => {
    handlerRan = true;
  });

  const r = res();
  await chain(ctx(), r);
  expect(handlerRan).toBe(false);
  expect(r.status).toBe(401);
});

test("router middleware wraps the handler and propagates errors", async () => {
  const router = new Router();
  const boom = new Error("downstream");
  router.use(recorder([], "outer"));
  router.use(async () => {
    throw boom;
  });
  router.get("/x", () => {
    throw new Error("handler must never run");
  });

  let caught: unknown;
  try {
    await router.handle(req("GET", "/x"), res());
  } catch (err) {
    caught = err;
  }
  expect(caught).toBe(boom);
});
