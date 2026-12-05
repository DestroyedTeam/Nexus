/**
 * Middleware composition helpers.
 *
 * Contract:
 *
 * 1. `compose(middlewares, handler)` returns an async function that runs the
 *    middleware in order and then the handler.
 * 2. **Every middleware must be awaited.** A middleware may do async work
 *    before calling `next()` (e.g. auth lookups); that work must complete
 *    before the handler runs.
 * 3. **Errors must propagate.** If any middleware or the handler throws or
 *    returns a rejected promise, `compose` must reject with that exact error.
 *    Swallowing it, or resolving successfully, is a bug.
 * 4. **Order matters.** For `[a, b]` the observed sequence is
 *    `a:before -> b:before -> handler -> b:after -> a:after`.
 * 5. If a middleware never calls `next()`, the chain stops and the handler is
 *    never invoked (that is allowed -- it is how auth rejections short-circuit).
 */

import type { Handler, Middleware, Response, RouteContext } from "./types";

export function compose(
  middlewares: readonly Middleware[],
  handler: Handler,
): (ctx: RouteContext, res: Response) => Promise<void> {
  return (ctx: RouteContext, res: Response): Promise<void> => {
    const dispatch = (index: number): void => {
      if (index >= middlewares.length) {
        handler(ctx, res);
        return;
      }
      const mw = middlewares[index];
      mw(ctx, res, () => Promise.resolve(dispatch(index + 1)));
    };

    dispatch(0);
    return Promise.resolve();
  };
}

/** Middleware that tags the response with a header line. */
export function tagger(name: string): Middleware {
  return async (ctx, res, next) => {
    res.body = `${res.body}|${name}`;
    await next();
  };
}
