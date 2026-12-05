/**
 * Hidden tests -- middleware composition edge cases.
 *
 * Must fail on the unmodified repo and pass once the composition contract in
 * `src/middleware.ts` is honoured.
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

async function settle(chain: (c: RouteContext, r: Response) => Promise<void>) {
  try {
    await chain(ctx(), res());
    return { ok: true as const, error: undefined };
  } catch (err) {
    return { ok: false as const, error: err };
  }
}

test("an empty middleware list still awaits an async handler", async () => {
  const trace: string[] = [];
  const chain = compose([], async () => {
    await Promise.resolve();
    trace.push("handler");
  });

  await chain(ctx(), res());
  expect(trace).toEqual(["handler"]);
});

test("an async handler rejection propagates", async () => {
  const boom = new Error("async handler failed");
  const chain = compose([], async () => {
    await Promise.resolve();
    throw boom;
  });

  const outcome = await settle(chain);
  expect(outcome.ok).toBe(false);
  expect(outcome.error).toBe(boom);
});

test("a rejection from the second middleware propagates", async () => {
  const boom = new Error("second failed");
  const trace: string[] = [];
  const first: Middleware = async (_c, _r, next) => {
    trace.push("first:before");
    await next();
    trace.push("first:after");
  };
  const second: Middleware = async () => {
    await Promise.resolve();
    throw boom;
  };

  const outcome = await settle(compose([first, second], () => {
    trace.push("handler");
  }));
  expect(outcome.ok).toBe(false);
  expect(outcome.error).toBe(boom);
  expect(trace).toEqual(["first:before"]);
});

test("a middleware may catch and swallow a downstream error", async () => {
  const boom = new Error("downstream");
  const trace: string[] = [];
  const catcher: Middleware = async (_c, _r, next) => {
    try {
      await next();
    } catch {
      trace.push("caught");
    }
    trace.push("after");
  };

  const outcome = await settle(compose([catcher], () => {
    throw boom;
  }));
  expect(outcome.ok).toBe(true);
  expect(trace).toEqual(["caught", "after"]);
});

test("middleware can mutate the response after next() resolves", async () => {
  const r = res();
  const wrapper: Middleware = async (_c, response, next) => {
    await next();
    response.body = `[${response.body}]`;
  };

  await compose([wrapper], (_c, response) => {
    response.body = "core";
  })(ctx(), r);

  expect(r.body).toBe("[core]");
});

test("a blocking middleware stops later middleware too", async () => {
  const trace: string[] = [];
  const blocker: Middleware = (_c, r) => {
    r.status = 403;
  };
  const later: Middleware = async (_c, _r, next) => {
    trace.push("later");
    await next();
  };

  const r = res();
  await compose([blocker, later], () => {
    trace.push("handler");
  })(ctx(), r);

  expect(trace).toEqual([]);
  expect(r.status).toBe(403);
});

test("a non-error throw value still propagates unchanged", async () => {
  const chain = compose([], () => {
    throw "plain string";
  });

  const outcome = await settle(chain);
  expect(outcome.ok).toBe(false);
  expect(outcome.error).toBe("plain string");
});

test("five middlewares nest in strict onion order", async () => {
  const trace: string[] = [];
  const mws: Middleware[] = ["a", "b", "c", "d", "e"].map((name) => {
    return async (_c, _r, next) => {
      trace.push(`${name}:before`);
      await next();
      trace.push(`${name}:after`);
    };
  });

  await compose(mws, () => {
    trace.push("handler");
  })(ctx(), res());

  expect(trace).toEqual([
    "a:before",
    "b:before",
    "c:before",
    "d:before",
    "e:before",
    "handler",
    "e:after",
    "d:after",
    "c:after",
    "b:after",
    "a:after",
  ]);
});

test("router propagates an error thrown by a later middleware", async () => {
  const boom = new Error("second mw");
  const router = new Router();
  router.use(async (_c, _r, next) => {
    await next();
  });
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

test("router leaves the response untouched when nothing matches", async () => {
  const router = new Router();
  let mwRan = false;
  router.use(async (_c, _r, next) => {
    mwRan = true;
    await next();
  });
  router.get("/x", (_c, r) => {
    r.body = "x";
  });

  const r = res();
  expect(await router.handle(req("GET", "/missing"), r)).toBe(false);
  expect(mwRan).toBe(false);
  expect(r.body).toBe("");
  expect(r.status).toBe(200);
});
