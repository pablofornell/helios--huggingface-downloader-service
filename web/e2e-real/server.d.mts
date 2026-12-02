export const PASSWORD: string;
export const BINARY: string;
export function checkBinary(): void;
export interface Server {
  url: string;
  dir: string;
  share: string;
  models: string;
  log(): string;
  pid(): number | null;
  start(): Promise<void>;
  stop(): Promise<number>;
  freeze(): void;
  thaw(): void;
  cleanUp(): Promise<void>;
  read(path: string): Promise<Uint8Array | null>;
  list(path: string): Promise<string[]>;
  exists(path: string): Promise<boolean>;
  makeFolder(path: string): Promise<unknown>;
  hideMarker(): Promise<void>;
  restoreMarker(): Promise<void>;
  write(path: string, text: string): Promise<void>;
}
export function makeServer(options: {
  port: number;
  hubBase?: string;
  token?: string;
  roots?: string[];
  home?: string;
}): Promise<Server>;
export function checkInterface(url: string): Promise<void>;
export type Call = (method: 'GET' | 'POST' | 'PUT' | 'DELETE', path: string, body?: unknown) => Promise<any>;
export function apiClient(server: Server): Promise<Call>;
export function setUp(server: Server): Promise<Call>;
