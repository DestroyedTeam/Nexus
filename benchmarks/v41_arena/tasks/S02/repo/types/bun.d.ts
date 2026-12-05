/**
 * Offline type declarations for the `bun:test` module.
 *
 * The evaluation machine has no network access and no `@types/bun`, so this
 * file provides just enough of the surface for `tsc --noEmit` to type-check
 * the test files under `strict: true`.
 *
 * Do not remove or rename -- `tsconfig.json` includes it.
 */
declare module "bun:test" {
  /** A value produced by `expect`. */
  export interface Matchers {
    toBe(expected: unknown): void;
    toEqual(expected: unknown): void;
    toBeUndefined(): void;
    toBeDefined(): void;
    toBeNull(): void;
    toBeTruthy(): void;
    toBeFalsy(): void;
    toContain(expected: unknown): void;
    toHaveLength(expected: number): void;
    toThrow(expected?: unknown): void;
    /** Asserts that the promise rejects. */
    rejects: {
      toThrow(expected?: unknown): Promise<void>;
      toBe(expected: unknown): Promise<void>;
    };
    /** Asserts that the promise resolves. */
    resolves: {
      toBe(expected: unknown): Promise<void>;
      toEqual(expected: unknown): Promise<void>;
    };
    not: Matchers;
  }

  export function expect(actual: unknown): Matchers;

  export function describe(name: string, fn: () => void | Promise<void>): void;
  export function test(
    name: string,
    fn: () => void | Promise<void>,
    timeout?: number,
  ): void;
  export function it(
    name: string,
    fn: () => void | Promise<void>,
    timeout?: number,
  ): void;

  export function beforeAll(fn: () => void | Promise<void>): void;
  export function beforeEach(fn: () => void | Promise<void>): void;
  export function afterAll(fn: () => void | Promise<void>): void;
  export function afterEach(fn: () => void | Promise<void>): void;
}
