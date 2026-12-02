// The few Node parts that the tests use. Keeps @types/node out of the dependencies.
declare const process: { env: Record<string, string | undefined> };
declare module 'node:fs/promises' {
  interface Bytes {
    readonly length: number;
    toString(): string;
  }
  export function readdir(path: string): Promise<string[]>;
  export function readFile(path: string): Promise<Bytes>;
  export function readFile(path: string, encoding: 'utf8'): Promise<string>;
}
declare module 'node:zlib' {
  export function gzipSync(data: { readonly length: number }): { readonly length: number };
}
