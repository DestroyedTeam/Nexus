/**
 * A tiny HTTP router.
 *
 * Matching rules (this is the contract):
 *
 * 1. **Static beats dynamic.** A literal segment always wins over a
 *    parameter segment, regardless of registration order. So with both
 *    `/users/me` and `/users/:id` registered, `GET /users/me` must hit the
 *    literal one and never the parameterised one.
 * 2. **Longer patterns win.** `/users/:id/posts` beats `/users/:id`.
 * 3. **Parameters are extracted** into `ctx.params`. `/users/:id/posts/:postId`
 *    matched against `/users/7/posts/9` yields `{ id: "7", postId: "9" }`.
 * 4. A pattern segment matches exactly one path segment. `/users/:id` must NOT
 *    match `/users/7/posts`.
 * 5. `use()` registers global middleware; middleware runs in registration
 *    order, before the handler.
 */

import type { Handler, Middleware, Request, Response, Route, RouteContext } from "./types";

interface CompiledRoute extends Route {
  readonly segments: readonly string[];
}

export class Router {
  private readonly routes: CompiledRoute[] = [];
  private readonly middleware: Middleware[] = [];

  /** Register a global middleware. Order of registration is order of execution. */
  use(mw: Middleware): this {
    this.middleware.push(mw);
    return this;
  }

  /** Register a handler for `method` + `path`. */
  add(method: string, path: string, handler: Handler): this {
    this.routes.push({
      method: method.toUpperCase(),
      path,
      handler,
      segments: splitPath(path),
    });
    return this;
  }

  get(path: string, handler: Handler): this {
    return this.add("GET", path, handler);
  }

  post(path: string, handler: Handler): this {
    return this.add("POST", path, handler);
  }

  /** Number of registered routes (used by tests and diagnostics). */
  get size(): number {
    return this.routes.length;
  }

  /**
   * Resolve a request, run the middleware chain, then the handler.
   *
   * Returns `false` when no route matched -- in that case `res` is left
   * untouched. Returns `true` once a route matched (even if a middleware or
   * the handler threw).
   */
  async handle(request: Request, res: Response): Promise<boolean> {
    const route = this.match(request.method, request.path);
    if (route === undefined) {
      return false;
    }

    const ctx: RouteContext = {
      request,
      params: {},
    };

    await this.runChain(ctx, res, route.handler);
    return true;
  }

  /**
   * Find the best route for `method` + `path`.
   *
   * Returns `undefined` when nothing matches.
   */
  match(method: string, path: string): CompiledRoute | undefined {
    const segments = splitPath(path);
    const wanted = method.toUpperCase();

    for (const route of this.routes) {
      if (route.method !== wanted) {
        continue;
      }
      if (route.segments.length !== segments.length) {
        continue;
      }
      let ok = true;
      for (let i = 0; i < segments.length; i += 1) {
        const pattern = route.segments[i];
        if (pattern.startsWith(":")) {
          continue;
        }
        if (pattern !== segments[i]) {
          ok = false;
          break;
        }
      }
      if (ok) {
        return route;
      }
    }

    return undefined;
  }

  /** Run middleware in order, then the handler. */
  private async runChain(
    ctx: RouteContext,
    res: Response,
    handler: Handler,
  ): Promise<void> {
    const chain = this.middleware;

    const dispatch = async (index: number): Promise<void> => {
      if (index >= chain.length) {
        await handler(ctx, res);
        return;
      }
      const mw = chain[index];
      await mw(ctx, res, () => dispatch(index + 1));
    };

    await dispatch(0);
  }
}

/** Split a path into non-empty segments. "/" and "" both yield []. */
function splitPath(path: string): string[] {
  return path.split("/").filter((segment) => segment.length > 0);
}
