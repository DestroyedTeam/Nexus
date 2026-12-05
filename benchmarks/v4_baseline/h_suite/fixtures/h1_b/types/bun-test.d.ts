declare module "bun:test" {
  export function describe(name: string, body: () => void): void;
  export function test(name: string, body: () => void | Promise<void>): void;
  interface Expectation {
    toBe(expected: unknown): void;
    rejects: { toBe(expected: unknown): Promise<void> };
  }
  export function expect(value: unknown): Expectation;
}
