export interface HubFile {
  path: string;
  data: Uint8Array;
  lfs: boolean;
  sha256: string;
  blobId: string;
}
export interface HubModel {
  id: string;
  commit: string;
  revisions: Record<string, string>;
  gated: false | 'auto' | 'manual';
  files: HubFile[];
}
export interface HubFailures {
  api: number;
  resolve: number;
  cdn: number;
  drop: number;
  corrupt: boolean;
  match: string;
}
export interface HubRequest {
  origin: 'hub' | 'cdn';
  method: string;
  path: string;
  range: string | null;
  token: string | null;
}
export interface Hub {
  base: string;
  cdnBase: string;
  models: Map<string, HubModel>;
  renamed: Map<string, string>;
  speed: number | null;
  fail: HubFailures;
  log: HubRequest[];
  transfers: number;
  maxTransfers: number;
  add(
    id: string,
    files: Record<string, number | string>,
    extra?: {
      downloads?: number;
      likes?: number;
      tags?: string[];
      pipeline_tag?: string | null;
      library_name?: string | null;
      gated?: false | 'auto' | 'manual';
      private?: boolean;
      lastModified?: string;
      revisions?: Record<string, string>;
    },
  ): HubModel;
  heal(): void;
  stop(): Promise<void>;
}
export function bytesFor(name: string, size: number): Uint8Array;
export function startHub(options: { port: number; cdnPort: number }): Promise<Hub>;
