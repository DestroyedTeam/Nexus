/**
 * Minimal ambient declaration for the `bun:test` module.
 *
 * The offline environment has no `@types/bun`, so this file teaches the
 * TypeScript compiler what `bun:test` exports. It only declares the surface
 * the test suite actually uses.
 */
declare module "bun:test" {
  export function test(name: string, fn: () => void | Promise<void>): void;
  export function describe(name: string, fn: () => void): void;
  export function beforeEach(fn: () => void): void;
  export function afterEach(fn: () => void): void;

  export interface Expect {
    toBe(expected: unknown): void;
    toEqual(expected: unknown): void;
    toBeDefined(): void;
    toBeUndefined(): void;
    toBeNull(): void;
    toBeTruthy(): void;
    toBeFalsy(): void;
    toContain(item: unknown): void;
    toHaveLength(length: number): void;
    toThrow(error?: unknown): void;
    toBeInstanceOf(cls: unknown): void;
    toBeGreaterThan(value: number): void;
    toBeLessThan(value: number): void;
  }

  export function expect(actual: unknown): Expect;
}
