/**
 * Minimal HTTP routing types.
 *
 * The framework is intentionally tiny: a handler receives the raw request and
 * a `RouteContext` whose `params` map holds the `:name` segments extracted from
 * the matched path.
 */

/** A parsed request. `path` never has a trailing slash (except the root "/"). */
export interface Request {
  readonly method: string;
  readonly path: string;
  readonly query: Readonly<Record<string, string>>;
}

/** What the client receives back. */
export interface Response {
  status: number;
  body: string;
}

/** Context handed to a handler. */
export interface RouteContext {
  readonly request: Request;
  /** Path parameters extracted from the matched pattern, e.g. `/users/:id`. */
  readonly params: Record<string, string>;
}

/** A terminal handler. Returning a value is not allowed -- always use `res`. */
export type Handler = (ctx: RouteContext, res: Response) => void | Promise<void>;

/**
 * Middleware wraps a handler. It must call `next()` exactly once to continue
 * the chain, and it may await it. If `next()` rejects, the middleware is
 * responsible for letting the error propagate (or handling it deliberately).
 */
export type Middleware = (
  ctx: RouteContext,
  res: Response,
  next: () => Promise<void>,
) => void | Promise<void>;

/** A registered route. */
export interface Route {
  readonly method: string;
  readonly path: string;
  readonly handler: Handler;
}
