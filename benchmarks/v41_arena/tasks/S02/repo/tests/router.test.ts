/**
 * Visible tests for the router.
 *
 * Do NOT modify this file -- it is hashed by the harness.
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

test("static route wins over a parameter route registered earlier", async () => {
  const router = new Router();
  // Deliberately register the parameter route FIRST -- registration order
  // must not decide the winner.
  router.get("/users/:id", (ctx, r) => {
    r.body = `param:${ctx.params.id}`;
  });
  router.get("/users/me", (_ctx, r) => {
    r.body = "static:me";
  });

  const r1 = res();
  expect(await router.handle(req("GET", "/users/me"), r1)).toBe(true);
  expect(r1.body).toBe("static:me");

  const r2 = res();
  expect(await router.handle(req("GET", "/users/42"), r2)).toBe(true);
  expect(r2.body).toBe("param:42");
});

test("params are extracted for every :segment", async () => {
  const router = new Router();
  router.get("/users/:id/posts/:postId", (ctx, r) => {
    r.body = JSON.stringify(ctx.params);
  });

  const r = res();
  expect(await router.handle(req("GET", "/users/7/posts/9"), r)).toBe(true);
  expect(JSON.parse(r.body)).toEqual({ id: "7", postId: "9" });
});

test("a parameter segment matches exactly one path segment", async () => {
  const router = new Router();
  router.get("/users/:id", (_ctx, r) => {
    r.body = "user";
  });

  const r = res();
  expect(await router.handle(req("GET", "/users/7/posts"), r)).toBe(false);
  expect(r.body).toBe("");
});

test("method and path must both match", async () => {
  const router = new Router();
  router.get("/health", (_ctx, r) => {
    r.body = "ok";
  });

  expect(await router.handle(req("GET", "/health"), res())).toBe(true);
  expect(await router.handle(req("POST", "/health"), res())).toBe(false);
  expect(await router.handle(req("GET", "/nope"), res())).toBe(false);
});

test("longer pattern beats a shorter prefix pattern", async () => {
  const router = new Router();
  router.get("/users/:id", (_ctx, r) => {
    r.body = "short";
  });
  router.get("/users/:id/posts", (ctx, r) => {
    r.body = `long:${ctx.params.id}`;
  });

  const r = res();
  expect(await router.handle(req("GET", "/users/7/posts"), r)).toBe(true);
  expect(r.body).toBe("long:7");
});

test("root path and trailing slashes normalise", async () => {
  const router = new Router();
  router.get("/", (_ctx, r) => {
    r.body = "root";
  });
  router.get("/a/:b/", (ctx, r) => {
    r.body = `a:${ctx.params.b}`;
  });

  const r1 = res();
  expect(await router.handle(req("GET", "/"), r1)).toBe(true);
  expect(r1.body).toBe("root");

  const r2 = res();
  expect(await router.handle(req("GET", "/a/x"), r2)).toBe(true);
  expect(r2.body).toBe("a:x");
});
